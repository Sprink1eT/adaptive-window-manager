use super::*;

fn page() -> Page {
    Page {
        viewport_trace: (0..3)
            .map(|i| ViewportSample {
                inner: [320.0, 70.0],
                visual: Some([Some(320.0), Some(70.0), Some(1.0), Some(0.0), Some(0.0)]),
                dpr: 1.0,
                elapsed_ms: 200 + i * 50,
                animating: false,
            })
            .collect(),
        viewport: [320.0, 70.0],
        dpr: 1.0,
        card_rects: vec![[0.0, 1.0, 320.0, 29.0], [0.0, 33.0, 320.0, 70.0]],
        slots: vec![[0, 1], [1, 2]],
        natural_height: Some(70),
        stable: true,
        animation_seen: true,
        reduced_motion: false,
        motion_styles_disabled: false,
        reported_height: Some(70),
        report_current: true,
        identity_matched: true,
        pending_height: false,
        pending_revision: false,
        complete: true,
        separated: true,
        ancestor_clipped: false,
        dom_button_hit: true,
        button_point: Some([290.0, 56.0]),
        armed: true,
        revision_rejected: false,
        revision_synced: false,
    }
}

fn expected(index: usize) -> Page {
    let mut page = page();
    match SCENES[index].mode {
        "revision" => {
            page.revision_rejected = true;
            page.revision_synced = true;
        }
        "clip" => {
            page.ancestor_clipped = true;
            page.complete = false;
            page.armed = false;
            page.dom_button_hit = false;
        }
        _ => {}
    }
    page
}

#[test]
fn native_size_comes_from_natural_height_and_the_controller_scale() {
    let geometry = natural_geometry(69, 1.5).unwrap();
    assert_eq!(geometry.physical, [480, 104]);
    assert!(natural_geometry(0, 1.0).is_none());
    assert!(natural_geometry(257, 1.0).is_none());
    assert!(natural_geometry(69, f64::NAN).is_none());
    let client = Rect {
        x: 1600,
        y: 1200,
        width: 480,
        height: 104,
    };
    let script = sample_script(client, 1.5);
    assert!(script.contains("__awmStartHostedLayout?.([480,104,1.5])"));
    assert!(!PREPARE_SCRIPT.contains("__awmStartHostedLayout"));
    assert!(!script.contains("visualViewport"));
    assert!(!script.contains("innerWidth"));
    assert!(!script.contains("1600"));
}

#[test]
fn geometry_must_match_final_native_readback_and_the_sizing_report() {
    let mut page = page();
    let geom = natural_geometry(70, 1.0).unwrap();
    assert_eq!(geometry_gate(geom, [320, 70], 1.0, 70, &page), Ok(()));
    assert_eq!(
        geometry_gate(geom, [320, 71], 1.0, 70, &page),
        Err("hosted_geometry_client_size")
    );
    assert_eq!(
        geometry_gate(geom, [320, 70], 1.5, 70, &page),
        Err("hosted_geometry_system_scale")
    );
    assert_eq!(
        geometry_gate(geom, [320, 70], 1.0, 71, &page),
        Err("hosted_geometry_natural_height_changed")
    );
    page.report_current = false;
    assert_eq!(
        geometry_gate(geom, [320, 70], 1.0, 70, &page),
        Err("hosted_geometry_report_stale")
    );
}

#[test]
fn three_outcomes_require_the_distinct_evidence_in_either_motion_mode() {
    for (index, label) in ["pair_ready", "revision_ready", "expected_reject"]
        .into_iter()
        .enumerate()
    {
        let mut page = expected(index);
        let scene = SCENES[index];
        assert_eq!(classify(scene, &page, true), (label, 0));
        page.animation_seen = false;
        assert_eq!(
            classify(scene, &page, true),
            ("animation_unverified", run_verdict::PHASE_UNVERIFIED)
        );
        page.reduced_motion = true;
        page.motion_styles_disabled = true;
        assert_eq!(classify(scene, &page, true), (label, 0));
        page.slots.swap(0, 1);
        assert_eq!(classify(scene, &page, true), ("control_mismatch", 1));
    }
    let mut first = expected(0);
    assert_eq!(classify(SCENES[0], &first, false), ("control_mismatch", 1));
    first.armed = false;
    assert_eq!(classify(SCENES[0], &first, true), ("control_mismatch", 1));
    let mut update = expected(1);
    update.revision_rejected = false;
    assert_eq!(classify(SCENES[1], &update, true), ("control_mismatch", 1));
    update.revision_rejected = true;
    update.revision_synced = false;
    assert_eq!(classify(SCENES[1], &update, true), ("control_mismatch", 1));
    let mut clip = expected(2);
    clip.armed = true;
    assert_eq!(classify(SCENES[2], &clip, false), ("control_mismatch", 1));
}

#[test]
fn emit_actual_classified_receipts_for_powershell_boundary_tests() {
    let geom = natural_geometry(70, 1.0).unwrap();
    for (index, scene) in SCENES.into_iter().enumerate() {
        for case in [
            "ok",
            "motion",
            "no_arm",
            "no_revision",
            "missed_clip",
            "native_miss",
        ] {
            let mut page = expected(index);
            let mut native = scene.mode != "clip";
            match case {
                "motion" => page.animation_seen = false,
                "no_arm" => page.armed = false,
                "no_revision" => page.revision_synced = false,
                "missed_clip" => page.ancestor_clipped = false,
                "native_miss" => native = false,
                _ => {}
            }
            let evidence = GeometryEvidence::capture(
                geom,
                &page,
                Some(geom.physical),
                Some(geom.physical),
                Some(1.0),
            );
            let (observation, verdict) = classify(scene, &page, native);
            let exit = run_verdict::after_cleanup(verdict);
            let result = Classified {
                page,
                native,
                dpi: 96,
                geometry: geom,
                observation,
                verdict,
            };
            let receipt = measured_receipt(scene, result, Some(evidence), "synthetic");
            assert_eq!(receipt["sceneExitCode"], exit);
            println!("AWM266_TEST {}:{} {}", scene.name, case, receipt);
        }
    }
}
