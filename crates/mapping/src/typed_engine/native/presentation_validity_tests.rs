use super::*;

#[test]
fn latched_renewal_refreshes_presentation_without_manufacturing_measurements() {
    let mut phase = phase(true, NativePolicy::Latched);
    admit(&mut phase, latched(baseline(1, 1, false), 1, 1, 200_000), 1);
    let request = phase.script_requests().pop().unwrap();
    phase.script_reply("script", &request.ticket, ScriptTransaction::default()).unwrap();
    phase.drain();
    let revision = phase.sample_revision();
    admit(&mut phase, latched(frame(2, &[]), 2, 90_000, 250_000), 90_000);
    for endpoint in [ep("game", "x"), ep("mapped", "value")] {
        let observation = phase.inspected_observation(&endpoint).unwrap();
        assert_eq!(observation.sample, &value(false));
        assert_eq!(observation.observed_at, Some(Counter(1)));
        assert_eq!(observation.captured_at, Some(Counter(1)));
        assert_eq!(observation.freshness_at, Some(Counter(90_000)));
        assert!(!observation.timeless);
    }
    assert_eq!(phase.inspected_observation(&ep("game", "x")).unwrap().captured_sequence, Counter(1));
    assert_eq!(phase.sample_revision(), revision);
    assert!(phase.script_requests().is_empty());
    assert!(phase.drain().is_empty());
    phase.advance(Counter(190_000)).unwrap();
    assert_eq!(phase.inspected_observation(&ep("mapped", "value")).unwrap().sample, &SignalSample::Stale);
}

#[test]
fn sampled_presentation_ages_from_measurement_and_never_lease_or_admission_time() {
    let mut phase = phase(false, NativePolicy::Sampled);
    admit(&mut phase, baseline(1, 10, true), 20);
    for endpoint in [ep("game", "x"), ep("mapped", "value")] {
        let observation = phase.inspected_observation(&endpoint).unwrap();
        assert_eq!(observation.observed_at, Some(Counter(20)));
        assert_eq!(observation.freshness_at, Some(Counter(10)));
    }
}
