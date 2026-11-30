use super::*;


    #[test]
    fn salvage_resets_after_contract_complete_and_crash_cleans_all_volatile_state() {
        let mut p = GameLogParser::new();
        p.parse_line(r#"<2026-11-25T01:30:00.000Z> [Notice] <RequestLocationInventory> Player[Moroxor] Location[nyx_levski]"#);
        p.parse_line(r#"<2026-11-25T01:30:05.000Z> [Notice] <Vehicle Control Flow> CVehicleMovementBase::SetDriver: 'DRAK_Vulture_952949575237'"#);
        p.parse_line(r#"<2026-11-25T01:31:00.000Z> [Notice] <SHUDEvent_OnNotification> Added notification "Contract Accepted: Claim #13151: Aegis Gladius Salvage Rights: ""#);
        p.parse_line(r#"<2026-11-25T01:31:02.000Z> [Notice] <SHUDEvent_OnNotification> Added notification "New Objective: Salvage the Aegis Gladius at CRU-L4 Shallow Fields Station.: ""#);

        for _ in 0..4 {
            p.parse_line(r#"<2026-11-25T01:33:09.935Z> [Notice] <SetSalvageRepairAmmoCount_NoTarget> user [Moroxor] add [50] ammo"#);
        }
        assert_eq!(p.state.salvage_lost_count, 4);
        assert_eq!(p.state.salvage_lost_units, 200);
        assert_eq!(p.state.active_contracts.len(), 1);

        // Contract complete MUST reset salvage & drop contract/objectives!
        let ev = p.parse_line(r#"<2026-11-25T01:35:00.000Z> [Notice] <SHUDEvent_OnNotification> Added notification "Contract Complete: Claim #13151: Aegis Gladius Salvage Rights: ""#);
        assert_eq!(ev.unwrap().kind, "contract_complete");
        assert_eq!(p.state.salvage_lost_count, 0);
        assert_eq!(p.state.salvage_lost_units, 0);
        assert!(p.state.active_contracts.is_empty());
        assert!(p.state.active_objectives.is_empty());

        // Start a second mission, lose salvage, then CRASH!
        p.parse_line(r#"<2026-11-25T01:36:00.000Z> [Notice] <SHUDEvent_OnNotification> Added notification "Contract Accepted: Claim #66672: Origin 890 Jump Salvage Rights: ""#);
        p.parse_line(r#"<2026-11-25T01:37:00.000Z> [Notice] <SetSalvageRepairAmmoCount_NoTarget> user [Moroxor] add [80] ammo"#);
        assert_eq!(p.state.salvage_lost_count, 1);

        let crash_ev = p.parse_line("Cloud Imperium Games public crash handler taking over...");
        assert_eq!(crash_ev.unwrap().kind, "game_crash");
        assert!(p.state.session_crashed);
        assert_eq!(p.state.location, "Unbekannt");
        assert_eq!(p.state.current_ship, "Zu Fuß / Unbekannt");
        assert!(!p.state.in_pilot_seat);
        assert!(p.state.active_contracts.is_empty());
        assert!(p.state.active_objectives.is_empty());
        assert_eq!(p.state.salvage_lost_count, 0);
        assert_eq!(p.state.salvage_lost_units, 0);
        assert_eq!(p.state.recent_events.len(), 1);
    }

    #[test]
    fn exited_monitored_space_and_objective_withdrawn() {
        let mut p = GameLogParser::new();
        p.parse_line(r#"<2026-11-25T01:00:00.000Z> [Notice] <SHUDEvent_OnNotification> Added notification "Entered Monitored Space: ""#);
        assert_eq!(p.state.monitored_space, Some(true));
        p.parse_line(r#"<2026-11-25T01:01:00.000Z> [Notice] <SHUDEvent_OnNotification> Added notification "Exited Monitored Space: ""#);
        assert_eq!(p.state.monitored_space, Some(false));

        p.parse_line(r#"<2026-11-25T01:02:00.000Z> [Notice] <SHUDEvent_OnNotification> Added notification "New Objective: Return to HDSF-Colfax: ""#);
        assert_eq!(p.state.active_objectives.len(), 1);
        p.parse_line(r#"<2026-11-25T01:03:00.000Z> [Notice] <SHUDEvent_OnNotification> Added notification "Objective Withdrawn: Return to HDSF-Colfax: ""#);
        assert!(p.state.active_objectives.is_empty());
    }

    #[test]
    fn sc_4_10_pilot_seat_and_ship_channel_lifecycle() {
        let mut p = GameLogParser::new();

        // 1. Boarding ship (multiline notification) updates ship name without claiming pilot seat yet
        let ev_board = p.parse_line(
            r#"<2026-11-26T21:51:52.643Z> [Notice] <SHUDEvent_OnNotification> Added notification "You have joined channel 'Gatac Hyun : Moroxor'."#,
        );
        assert_eq!(ev_board.unwrap().kind, "ship_board");
        assert_eq!(p.state.current_ship, "Gatac Hyun");
        assert!(!p.state.in_pilot_seat);

        // 2. Sitting in pilot seat triggers GetStarmapRouteSegmentData -> in_pilot_seat = true
        let ev_seat = p.parse_line(
            r#"<2026-11-26T21:52:18.485Z> [Notice] <Failed to get starmap route data!> [ItemNavigation][CL][1084] | NOT AUTH | GAMA_Hyun_952949575156[952949575156]|CSCItemNavigation::GetStarmapRouteSegmentData|No Route loaded! [Team_CGP4][QuantumTravel]"#,
        );
        assert_eq!(ev_seat.unwrap().kind, "ship_enter");
        assert_eq!(p.state.current_ship, "Gatac Hyun");
        assert!(p.state.in_pilot_seat);

        // Repeated nav ticks while seated produce ZERO duplicate events
        assert!(
            p.parse_line(
                r#"<2026-11-26T21:52:45.000Z> [Notice] <Failed to get starmap route data!> [ItemNavigation][CL][1084] | NOT AUTH | GAMA_Hyun_952949575156[952949575156]|CSCItemNavigation::GetStarmapRouteSegmentData|No Route loaded! [Team_CGP4][QuantumTravel]"#,
            )
            .is_none()
        );

        // 3. Standing up from pilot seat triggers ClearDriver -> in_pilot_seat = false (still aboard ship)
        let ev_exit = p.parse_line(
            r#"<2026-11-26T21:53:01.859Z> [Notice] <Vehicle Control Flow> CVehicleMovementBase::ClearDriver: Local client node [204771963540] releasing control token for 'GAMA_Hyun_952949575156' [952949575156] [Team_CGP4][Vehicle]"#,
        );
        assert_eq!(ev_exit.unwrap().kind, "ship_exit");
        assert!(!p.state.in_pilot_seat);
        assert_eq!(p.state.current_ship, "Gatac Hyun");

        // 4. Leaving ship completely triggers channel leave -> Zu Fuß / Unbekannt
        let ev_leave = p.parse_line(
            r#"<2026-11-26T21:54:29.222Z> [Notice] <SHUDEvent_OnNotification> Added notification "You have left the channel 'Gatac Hyun : Moroxor'."#,
        );
        assert_eq!(ev_leave.unwrap().kind, "ship_leave");
        assert!(!p.state.in_pilot_seat);
        assert_eq!(p.state.current_ship, "Zu Fuß / Unbekannt");
    }
