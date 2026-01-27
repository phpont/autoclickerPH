use std::time::Duration;

#[test]
fn test_cps_timing_accuracy() {
    let test_cases = vec![
        (1, 1000.0),
        (10, 100.0),
        (20, 50.0),
        (50, 20.0),
        (100, 10.0),
    ];

    for (cps, expected_ms) in test_cases {
        let interval = Duration::from_secs_f64(1.0 / cps as f64);
        let actual_ms = interval.as_secs_f64() * 1000.0;
        assert!(
            (actual_ms - expected_ms).abs() < 0.01,
            "CPS {} should have interval {}ms, got {}ms",
            cps,
            expected_ms,
            actual_ms
        );
    }
}

#[test]
fn test_cps_clamping_bounds() {
    let clamped_zero = 0u32.clamp(1, 100);
    let clamped_negative_equivalent = 0u32.clamp(1, 100);
    let clamped_over = 500u32.clamp(1, 100);
    let clamped_at_min = 1u32.clamp(1, 100);
    let clamped_at_max = 100u32.clamp(1, 100);

    assert_eq!(clamped_zero, 1);
    assert_eq!(clamped_negative_equivalent, 1);
    assert_eq!(clamped_over, 100);
    assert_eq!(clamped_at_min, 1);
    assert_eq!(clamped_at_max, 100);
}

#[test]
fn test_sleep_compensation_logic() {
    let interval = Duration::from_millis(50);
    let simulated_work_time = Duration::from_millis(10);

    let sleep_time = if simulated_work_time < interval {
        interval - simulated_work_time
    } else {
        Duration::ZERO
    };

    assert_eq!(sleep_time, Duration::from_millis(40));

    let long_work = Duration::from_millis(60);
    let no_sleep = if long_work < interval {
        interval - long_work
    } else {
        Duration::ZERO
    };

    assert_eq!(no_sleep, Duration::ZERO);
}

#[test]
fn test_interval_precision_at_high_cps() {
    let high_cps = 100u32;
    let interval = Duration::from_secs_f64(1.0 / high_cps as f64);

    assert!(interval >= Duration::from_millis(10));
    assert!(interval < Duration::from_millis(11));
}
