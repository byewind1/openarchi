//! W1-B: purely additive helpers the shared tracker needs for unit conversion.

use openarchi_core::precision_input::{LengthUnit, NumericDraft, Quantity};

#[test]
fn w1b_length_units_round_trip_meters() {
    for unit in [
        LengthUnit::Meter,
        LengthUnit::Centimeter,
        LengthUnit::Millimeter,
        LengthUnit::Foot,
        LengthUnit::Inch,
    ] {
        let meters = 2.5;
        let displayed = unit.from_meters(meters);
        assert!(
            (unit.to_meters(displayed) - meters).abs() < 1e-12,
            "{unit:?}"
        );
    }
    assert!((LengthUnit::Millimeter.from_meters(2.5) - 2500.).abs() < 1e-9);
    assert!((LengthUnit::Foot.from_meters(0.3048) - 1.).abs() < 1e-9);
    assert!((LengthUnit::Inch.to_meters(12.) - 0.3048).abs() < 1e-12);
}

#[test]
fn w1b_quantity_symbols_stay_stable_for_the_tracker_readout() {
    assert_eq!(Quantity::Length(LengthUnit::Meter).symbol(), "m");
    assert_eq!(Quantity::Length(LengthUnit::Millimeter).symbol(), "mm");
    assert_eq!(Quantity::Length(LengthUnit::Foot).symbol(), "ft");
    assert_eq!(Quantity::Angle.symbol(), "°");
    assert!(Quantity::Angle.is_angle());
    assert!(!Quantity::Length(LengthUnit::Inch).is_angle());
}

#[test]
fn w1b_numeric_draft_uses_the_same_conversion_as_the_tracker() {
    let millimeters = 2.5 / LengthUnit::Millimeter.meters_per_unit();
    let mut draft =
        NumericDraft::new(millimeters, Quantity::Length(LengthUnit::Millimeter)).unwrap();
    draft.input("1ft", f64::is_finite);
    assert!((draft.confirm().unwrap() - 304.8).abs() < 1e-9);
    let mut angle = NumericDraft::new(0., Quantity::Angle).unwrap();
    angle.input("90°", f64::is_finite);
    assert_eq!(angle.confirm(), Ok(90.));
}
