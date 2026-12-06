//! Tests for independent accordion expand/collapse and thin scrollbar styling.
#![cfg(feature = "desktop")]

use clothcraft::atelier::css_runner::RunnerAction;

#[test]
fn typed_action_queue_preserves_order_and_duplicates() {
    use cssimpler::ActionQueue;

    let queue = ActionQueue::new();
    for action in [
        RunnerAction::Step,
        RunnerAction::Accordion(0),
        RunnerAction::Step,
    ] {
        queue.push(action);
    }

    let mut batch = Vec::new();
    queue.drain_into(&mut batch);
    assert_eq!(
        batch,
        [
            RunnerAction::Step,
            RunnerAction::Accordion(0),
            RunnerAction::Step,
        ],
        "typed actions retain FIFO order and repeated commands"
    );
}

#[test]
fn day_night_switch_keeps_thumb_craters_and_sky_shapes_in_both_modes() {
    use clothcraft::atelier::css_ui::icons::icon_day_night_switch;
    use cssimpler::core::Node;

    let dark_node = icon_day_night_switch(true);
    let light_node = icon_day_night_switch(false);

    let check_switch = |node: &Node, expected_mode: &str| {
        let Node::Element(elem) = node else {
            panic!("switch root must be an ElementNode");
        };
        assert!(
            elem.classes.iter().any(|c| c == expected_mode),
            "switch must have {expected_mode} class"
        );
        assert!(
            elem.classes.iter().any(|c| c == "day-night-switch"),
            "switch must have day-night-switch class"
        );

        // Handler knob
        let handler_node = elem
            .children
            .iter()
            .find(|child| {
                if let Node::Element(e) = child {
                    e.classes.iter().any(|c| c == "switch-thumb")
                } else {
                    false
                }
            })
            .expect("switch must contain handler knob");

        let Node::Element(handler) = handler_node else {
            panic!("handler must be Element");
        };
        assert_eq!(handler.children.len(), 3, "handler must contain 3 craters");
        for i in 1..=3 {
            let crater_class = format!("crater{i}");
            assert!(
                handler.children.iter().any(|child| {
                    if let Node::Element(e) = child {
                        e.classes.iter().any(|c| c == &crater_class)
                    } else {
                        false
                    }
                }),
                "handler must contain {crater_class}"
            );
        }

        // Five persistent shapes animate between clouds and stars.
        for i in 1..=5 {
            let star_class = format!("shape{i}");
            assert!(
                elem.children.iter().any(|child| {
                    if let Node::Element(e) = child {
                        e.classes.iter().any(|c| c == &star_class)
                    } else {
                        false
                    }
                }),
                "switch must contain {star_class}"
            );
        }
    };

    check_switch(&dark_node, "dark");
    check_switch(&light_node, "light");
}
