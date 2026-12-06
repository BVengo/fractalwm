use super::*;
use serde_json::json;

fn wire<Q: Query>(query: Q) -> Q::Output {
    let result = execute(Q::METHOD, serde_json::to_value(&query).unwrap()).unwrap();
    let result = serde_json::from_value(result).unwrap();
    assert!(query.accepts(&result));
    result
}

fn bounds() -> Rect {
    Rect {
        x: 0,
        y: 0,
        width: 1000,
        height: 800,
    }
}

#[test]
fn gesture_state_survives_independent_worker_calls() {
    assert_eq!(wire(SwipeBegin { fingers: 2 }), Some(SwipeKind::Focus));
    assert_eq!(wire(SwipeBegin { fingers: 4 }), Some(SwipeKind::Overview));
    assert_eq!(wire(SwipeBegin { fingers: 5 }), None);
    assert_eq!(
        wire(SwipeEffect {
            kind: SwipeKind::Overview,
            delta: (0.0, -90.0).into()
        }),
        Some(GestureEffect::Overview(true))
    );
    assert_eq!(
        wire(SwipeEffect {
            kind: SwipeKind::Overview,
            delta: (90.0, 0.0).into()
        }),
        None
    );
    assert_eq!(
        wire(SwipeEffect {
            kind: SwipeKind::Focus,
            delta: (39.0, 0.0).into()
        }),
        None
    );
    let (camera, last, pinch_scale) = wire(GestureMotion {
        camera: CameraRect::default(),
        pinch: true,
        delta: (50.0, 50.0).into(),
        scale: 2.0,
        last: (200.0, 100.0).into(),
        pinch_scale: 1.0,
        bounds: bounds(),
    });
    let (camera, last, _) = wire(GestureMotion {
        camera,
        pinch: true,
        delta: (50.0, 50.0).into(),
        scale: 4.0,
        last,
        pinch_scale,
        bounds: bounds(),
    });
    assert_eq!((camera.width, camera.height), (0.25, 0.25));
    assert_eq!(last, (300.0, 200.0).into());
    assert_eq!(
        camera
            .project(
                Rect {
                    x: 200,
                    y: 100,
                    width: 1,
                    height: 1
                },
                bounds()
            )
            .x,
        300
    );
}

#[test]
fn navigation_snapshots_preserve_overview_return_and_reject_unknown_identities() {
    let mut state = navigation::ViewNavigation::default();
    state.set(vec![0, 1]);
    let (state, changed) = wire(Navigation {
        state,
        command: navigation::Command::Overview {
            enabled: Some(true),
            resolved: None,
        },
        identities: 2,
    });
    assert!(changed);
    let (state, changed) = wire(Navigation {
        state,
        command: navigation::Command::Overview {
            enabled: Some(false),
            resolved: Some(vec![0, 1]),
        },
        identities: 2,
    });
    assert!(changed);
    assert_eq!(state.current(), [0, 1]);
    let request = Navigation {
        state: state.clone(),
        command: navigation::Command::Back,
        identities: 2,
    };
    let mut corrupt = state;
    corrupt.set(vec![99]);
    assert!(!request.accepts(&(corrupt, true)));
}

#[test]
fn focus_navigation_can_leave_a_zoomed_frame_and_stops_at_edges() {
    let left = Rect {
        width: 500,
        ..bounds()
    };
    let right = Rect { x: 500, ..left };
    let request = FocusNavigation {
        target: Some(0),
        selection: vec![0],
        rectangles: vec![(0, left), (1, right)],
        direction: FocusDirection::Right,
    };
    assert_eq!(wire(request.clone()), (Some(1), Some(vec![1])));
    assert_eq!(
        wire(FocusNavigation {
            direction: FocusDirection::Left,
            ..request.clone()
        }),
        (None, None)
    );
    assert_eq!(
        wire(FocusNavigation {
            selection: vec![],
            ..request
        }),
        (Some(1), None)
    );
}

#[test]
fn shortcut_aliases_respect_explicit_bindings_and_extra_modifiers() {
    let key = KeyChord {
        ctrl: true,
        alt: true,
        shift: false,
        logo: false,
        extra: false,
        key: 0x3d,
    };
    let plus = KeyChord {
        shift: true,
        key: 0x2b,
        ..key
    };
    assert_eq!(
        wire(Shortcut {
            bindings: vec![(Action::ZoomIn, key)],
            key: plus
        }),
        Some(Action::ZoomIn)
    );
    assert_eq!(
        wire(Shortcut {
            bindings: vec![(Action::ZoomIn, key), (Action::Launch, plus)],
            key: plus
        }),
        Some(Action::Launch)
    );
    assert_eq!(
        wire(Shortcut {
            bindings: vec![(Action::ZoomIn, key)],
            key: KeyChord { extra: true, ..key }
        }),
        None
    );
}

#[test]
fn desktop_result_contracts_reject_invalid_values() {
    let camera = CameraPan {
        camera: CameraRect::default(),
        delta: (0.0, 0.0).into(),
        bounds: bounds(),
    };
    assert!(!camera.accepts(&CameraRect {
        width: 0.0,
        ..CameraRect::default()
    }));
    assert!(!camera.accepts(&CameraRect {
        x: f64::NAN,
        ..CameraRect::default()
    }));
    let plan = ActionPlan {
        action: Action::ZoomIn,
        native: false,
        development: false,
        focused: true,
        overview: false,
    };
    assert!(!plan.accepts(&vec![Action::RebuildHost]));
    assert!(!plan.accepts(&vec![Action::SwitchVt(1)]));
    assert!(!plan.accepts(&vec![Action::ZoomIn; 17]));
    let help = HelpRows {
        panel: bounds(),
        bindings: vec!["Meta+R".into()],
        offset: 0,
    };
    assert!(!help.accepts(&vec![(99, bounds())]));
    let motion = MotionRect {
        from: bounds(),
        target: bounds(),
        elapsed: 0.1,
    };
    assert!(!motion.accepts(&Rect {
        x: i32::MAX,
        width: 1,
        ..bounds()
    }));
    let scroll = ScrollStep {
        amount: 0.0,
        last_time: None,
        delta: 0.0,
        time: 0,
    };
    assert!(!scroll.accepts(&(0.0, None, i32::MIN)));
    // Decorations can be deliberately hidden with tab_height = 0.
    let hidden = Rect {
        height: 0,
        ..bounds()
    };
    assert_eq!(
        wire(MotionRect {
            from: hidden,
            target: hidden,
            elapsed: 0.1
        }),
        hidden
    );
    assert!(execute("NonexistentQuery", json!({})).is_err());
    assert!(execute("SwipeBegin", json!({"fingers":"two"})).is_err());
}

#[test]
fn visual_queries_animate_and_respect_explicit_appearance_overrides() {
    let defaults = wire(AppearancePolicy {
        overrides: json!({}),
    })
    .unwrap();
    let custom = wire(AppearancePolicy {
        overrides: json!({"gap": 7, "background": [0.2, 0.3, 0.4, 1.0]}),
    })
    .unwrap();
    assert_eq!(custom.gap, 7);
    for radius in [0, 24, 256] {
        assert_eq!(
            wire(AppearancePolicy {
                overrides: json!({"corner_radius": radius})
            })
            .unwrap()
            .corner_radius,
            radius
        );
    }
    assert_eq!(custom.border_width, defaults.border_width);
    for overrides in [
        json!({"gap": -1}),
        json!({"corner_radius": -1}),
        json!({"corner_radius": 257}),
        json!({"corner_radius": 1.5}),
        json!({"unknown": 1}),
        json!({"background": [0.1]}),
    ] {
        assert!(wire(AppearancePolicy { overrides }).is_err());
    }
    let target = CameraRect {
        width: 0.5,
        height: 0.5,
        ..CameraRect::default()
    };
    let (mid, finished) = wire(CameraAnimation {
        from: CameraRect::default(),
        target,
        elapsed: 0.01,
    });
    assert!(!finished);
    assert!(mid.width > target.width && mid.width < 1.0);
    assert_eq!(
        wire(CameraAnimation {
            from: mid,
            target,
            elapsed: 1.0
        }),
        (target, true)
    );
    let (amount, last_time, steps) = wire(ScrollStep {
        amount: 0.6,
        last_time: Some(100),
        delta: 0.6,
        time: 110,
    });
    assert_eq!(steps, 1);
    assert_eq!(
        wire(ScrollStep {
            amount,
            last_time,
            delta: -0.6,
            time: 120
        })
        .2,
        0
    );
}

#[test]
fn desktop_queries_use_the_same_versioned_worker_protocol_as_layout() {
    let request = crate::protocol::Request {
        version: crate::protocol::VERSION,
        layout: crate::Layout::default(),
        method: "desktop".into(),
        arguments: vec![json!("SwipeBegin"), json!({"fingers":4})],
    };
    let response = crate::protocol::execute(request).unwrap();
    assert_eq!(response.result, json!("Overview"));
    assert!(response.layout.windows().is_empty());
}
