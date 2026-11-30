use super::*;
use crate::brain::openai::{
    accumulate_openai_tool_deltas, build_whisper_multipart, parse_openai_sse_chunk,
};
use crate::brain::stream::AudioStreamParser;
use serde_json::Value;
use std::collections::BTreeMap;


    #[test]
    fn sentence_splitter_streams_cleanly_and_protects_versions_and_abbrevs() {
        let mut s = SentenceSplitter::new();
        assert!(s.push("In Star Citizen 4.10.0 ").is_empty());
        assert!(s.push("gibt es z.B. oft Desyncs").is_empty());
        let out = s.push(". Aber deine Vulture hält durch! ");
        assert_eq!(
            out,
            vec![
                "In Star Citizen 4.10.0 gibt es z.B. oft Desyncs.",
                "Aber deine Vulture hält durch!"
            ]
        );
        assert!(s.push("Bleib wachsam").is_empty());
        assert_eq!(s.flush().as_deref(), Some("Bleib wachsam"));
    }

    #[test]
    fn audio_stream_parser_separates_transcript_and_streams_speech_sentences() {
        let mut p = AudioStreamParser::new();
        assert!(p.push("TRANSCRIPT: Wo bin ich gerade?\n").is_empty());
        let s1 = p.push("SPEECH: Du bist bei Orison. ");
        assert_eq!(s1, vec!["Du bist bei Orison."]);
        let s2 = p.push("Deine Vulture wartet im Hangar.");
        assert!(s2.is_empty());
        let (tr, sp, tail) = p.finish();
        assert_eq!(tr, "Wo bin ich gerade?");
        assert_eq!(sp, "Du bist bei Orison. Deine Vulture wartet im Hangar.");
        assert_eq!(tail.as_deref(), Some("Deine Vulture wartet im Hangar."));
    }

    #[test]
    fn openai_sse_delta_and_whisper_multipart_and_provider_routing() {
        let chunk = r#"{"choices":[{"delta":{"content":"Alles klar!"}}]}"#;
        let parsed = parse_openai_sse_chunk(chunk).unwrap();
        assert_eq!(parsed.content.as_deref(), Some("Alles klar!"));

        let (ct, body) = build_whisper_multipart(b"RIFFtest", "whisper-large-v3-turbo", "de");
        assert!(ct.starts_with("multipart/form-data; boundary="));
        let body_str = String::from_utf8_lossy(&body);
        assert!(body_str.contains("whisper-large-v3-turbo"));
        assert!(body_str.contains("filename=\"ptt.wav\""));
        assert!(body_str.contains("RIFFtest"));

        let mut cfg = AppConfig::default();
        cfg.gemini.api_key = "g-key".into();
        assert_eq!(provider_order(&cfg), vec![ProviderKind::Gemini]);

        cfg.openai.api_key = "gsk-key".into();
        assert_eq!(
            provider_order(&cfg),
            vec![ProviderKind::OpenAi, ProviderKind::Gemini]
        );

        cfg.llm.provider = "gemini".into();
        assert_eq!(
            provider_order(&cfg),
            vec![ProviderKind::Gemini, ProviderKind::OpenAi]
        );
    }

    #[test]
    fn openai_sse_tool_call_streaming_and_arg_parsing() {
        let mut map = BTreeMap::new();
        let c1 = r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_abc","type":"function","function":{"name":"execute_ship_commands","arguments":"{\"commands\":[{\"action_id\":"}}]}}]}"#;
        let c2 = r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\"landing_gear\"},{\"action_id\":\"power_shields\",\"repeat\":3}]}"}}]}}]}"#;

        accumulate_openai_tool_deltas(&mut map, parse_openai_sse_chunk(c1).unwrap().tool_deltas);
        accumulate_openai_tool_deltas(&mut map, parse_openai_sse_chunk(c2).unwrap().tool_deltas);

        let tc = map.get(&0).unwrap();
        assert_eq!(tc.id, "call_abc");
        assert_eq!(tc.name, "execute_ship_commands");
        let val: Value = serde_json::from_str(&tc.arguments).unwrap();
        let (cmds, _) = parse_ship_commands_args(&val);
        assert_eq!(cmds.len(), 2);
        assert_eq!(cmds[0].action_id, "landing_gear");
        assert_eq!(cmds[0].repeat, None);
        assert_eq!(cmds[1].action_id, "power_shields");
        assert_eq!(cmds[1].repeat, Some(3));
    }

    #[test]
    fn gemini_tool_args_with_pilot_transcript_and_local_confirmation() {
        let args = json!({
            "pilot_transcript": "Fahrwerk raus und Schilde nach vorne",
            "commands": [
                { "action_id": "landing_gear" },
                { "action_id": "shields_front", "repeat": 2 }
            ]
        });
        let (cmds, tr) = parse_ship_commands_args(&args);
        assert_eq!(tr.as_deref(), Some("Fahrwerk raus und Schilde nach vorne"));
        assert_eq!(cmds.len(), 2);
        assert_eq!(cmds[1].repeat, Some(2));

        let msg = format_local_tool_confirmation(&[
            ToolExecutionResult {
                action_id: "landing_gear".into(),
                action_name: "Fahrwerk umschalten".into(),
                ok: true,
                outcome: "executed".into(),
                message: "Ausgeführt".into(),
            },
            ToolExecutionResult {
                action_id: "self_destruct".into(),
                action_name: "GESPERRT".into(),
                ok: false,
                outcome: "blocked".into(),
                message: "Blockiert: Selbstzerstörung".into(),
            },
        ]);
        assert!(msg.contains("Fahrwerk umschalten"));
        assert!(msg.contains("Blockiert"));
    }

    #[test]
    fn custom_system_prompt_supports_placeholders_and_preserves_technical_blocks() {
        let mut cfg = AppConfig::default();
        cfg.pilot.name = "Commander".into();
        cfg.copilot.name = "Cora".into();
        cfg.copilot.sarcasm_level = 8;
        cfg.copilot.system_prompt =
            "Du bist {bot} für {pilot} (Sarkasmus {sarcasm}/10). Bleib knallhart direkt.".into();

        let prompt = CoraBrain::build_system_prompt(&cfg, true, None);
        assert!(prompt.contains("Du bist Cora für Commander (Sarkasmus 8/10). Bleib knallhart direkt."));
        assert!(prompt.contains("TRANSCRIPT:"));
        assert!(prompt.contains("SPEECH:"));
        assert!(!prompt.contains("billigen Sci-Fi-Klischees"));
    }

    #[test]
    fn tool_spec_merge_combines_ship_controls_and_uex_tools() {
        let ctrl_spec = ToolSpec {
            catalog_prompt: "CONTROLS_PROMPT".into(),
            openai_tools: crate::controls::ControlManager::build_openai_tools_json(),
            gemini_tools_text: crate::controls::ControlManager::build_gemini_tools_json(false),
            gemini_tools_audio: crate::controls::ControlManager::build_gemini_tools_json(true),
        };
        let uex_spec = crate::uex::build_uex_tool_spec(&crate::config::UexConfig::default());
        let merged = ToolSpec::merge(vec![ctrl_spec, uex_spec]).unwrap();
        assert!(merged.catalog_prompt.contains("CONTROLS_PROMPT"));
        assert!(merged.catalog_prompt.contains("UEX CORP"));
        assert_eq!(merged.openai_tools.as_array().unwrap().len(), 5);
        assert_eq!(
            merged.gemini_tools_text[0]["functionDeclarations"]
                .as_array()
                .unwrap()
                .len(),
            5
        );
        assert_eq!(
            merged.gemini_tools_audio[0]["functionDeclarations"]
                .as_array()
                .unwrap()
                .len(),
            5
        );
    }
