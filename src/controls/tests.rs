use super::*;


    #[test]
    fn all_builtin_actions_parse_cleanly_and_have_no_dangerous_combos() {
        let tmp = std::env::temp_dir().join("cora_ctrl_builtin_nonexistent.toml");
        let mgr = ControlManager::new(tmp, "dry_run");
        assert!(mgr.actions().len() >= 25);
        for a in mgr.actions() {
            let steps = parse_key_sequence(&a.keys)
                .unwrap_or_else(|e| panic!("Built-in '{}' has invalid keys '{}': {e}", a.id, a.keys));
            assert!(!a.dangerous, "Built-in '{}' should not be dangerous", a.id);
            assert!(
                check_dangerous_id(&a.id).is_none(),
                "Built-in '{}' tripped dangerous ID check",
                a.id
            );
            for s in &steps {
                assert!(
                    s.dangerous_reason().is_none(),
                    "Built-in '{}' has dangerous keybind '{}'",
                    a.id,
                    a.keys
                );
            }
        }
    }

    #[test]
    fn safety_guards_block_and_log_dangerous_and_pilot_seat() {
        let tmp = std::env::temp_dir().join(format!("cora_ctrl_safety_{}.toml", std::process::id()));
        let _ = std::fs::remove_file(&tmp);
        let mut mgr = ControlManager::new(tmp.clone(), "dry_run");

        let mut cfg = ControlsConfig::default();
        cfg.backend = "dry_run".into();
        cfg.dry_run = true;
        cfg.block_dangerous = true;

        let mut state = ShipState::default();
        state.in_pilot_seat = false;

        // 1. Dangerous unknown ID is blocked & logged
        let res = mgr.execute_action(&cfg, &state, "self_destruct", None, "llm");
        assert!(!res.ok);
        assert_eq!(res.outcome, "blocked");
        assert_eq!(mgr.snapshot(true).audit_log.len(), 1);

        // 2. Custom action bound to Backspace is ALSO blocked & logged
        mgr.upsert_action(
            "boom".into(),
            "Boom".into(),
            "Benutzer".into(),
            "Test".into(),
            "Backspace".into(),
            vec!["boom".into()],
            true,
            false,
        )
        .unwrap();
        let res2 = mgr.execute_action(&cfg, &state, "boom", None, "llm");
        assert!(!res2.ok);
        assert_eq!(res2.outcome, "blocked");

        // 3. Pilot-seat check blocks when enabled and not in seat
        cfg.require_pilot_seat = true;
        let res3 = mgr.execute_action(&cfg, &state, "landing_gear", None, "llm");
        assert!(!res3.ok);
        assert_eq!(res3.outcome, "blocked");

        state.in_pilot_seat = true;
        let res4 = mgr.execute_action(&cfg, &state, "landing_gear", None, "llm");
        assert!(res4.ok);
        assert_eq!(res4.outcome, "dry_run");

        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn local_fallback_matches_single_multi_repeat_and_blocks_dangerous() {
        let tmp = std::env::temp_dir().join("cora_ctrl_fb_nonexistent.toml");
        let mgr = ControlManager::new(tmp, "dry_run");

        // Single command
        assert_eq!(
            mgr.match_local_fallback("Fahrwerk ausfahren bitte", true),
            FallbackMatch::Matched(vec![("landing_gear".into(), None)])
        );

        // Multi-command with conjunction
        assert_eq!(
            mgr.match_local_fallback("Fahrwerk raus und Landeerlaubnis holen", true),
            FallbackMatch::Matched(vec![
                ("landing_gear".into(), None),
                ("atc_landing".into(), None),
            ])
        );

        // Repeat extraction
        assert_eq!(
            mgr.match_local_fallback("3 mal Energie auf Waffen", true),
            FallbackMatch::Matched(vec![("power_weapons".into(), Some(3))])
        );

        // Word boundary safety ("vielleicht" must NOT trigger "licht")
        assert_eq!(
            mgr.match_local_fallback("Vielleicht fliegen wir später nach Orison", true),
            FallbackMatch::None
        );

        // Dangerous voice attempt blocked
        assert!(matches!(
            mgr.match_local_fallback("Aktiviere die Selbstzerstörung!", true),
            FallbackMatch::DangerousBlocked { .. }
        ));
    }

    #[test]
    fn controls_toml_override_and_reset_roundtrip() {
        let tmp = std::env::temp_dir().join(format!("cora_ctrl_rt_{}.toml", std::process::id()));
        let _ = std::fs::remove_file(&tmp);
        {
            let mut mgr = ControlManager::new(tmp.clone(), "dry_run");
            mgr.upsert_action(
                "landing_gear".into(),
                "Fahrwerk Custom".into(),
                "Flug & Landung".into(),
                "Custom key".into(),
                "G".into(),
                vec!["fahrwerk".into()],
                true,
                false,
            )
            .unwrap();
            let a = mgr.find_action("landing_gear").unwrap();
            assert!(a.builtin);
            assert!(a.overridden);
            assert_eq!(a.keys, "G");
        }
        {
            let mut mgr = ControlManager::new(tmp.clone(), "dry_run");
            let a = mgr.find_action("landing_gear").unwrap();
            assert!(a.overridden);
            assert_eq!(a.keys, "G");

            mgr.reset_action("landing_gear").unwrap();
            let reset = mgr.find_action("landing_gear").unwrap();
            assert!(!reset.overridden);
            assert_eq!(reset.keys, "N");
        }
        let _ = std::fs::remove_file(&tmp);
    }
