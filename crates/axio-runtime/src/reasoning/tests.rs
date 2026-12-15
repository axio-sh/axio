use super::*;
use Level::*;

#[test]
fn levels_have_one_name_each_in_increasing_order() {
    let names: Vec<&str> = Level::ALL.iter().map(|level| level.name()).collect();
    assert_eq!(
        names,
        ["off", "minimal", "low", "medium", "high", "xhigh", "max"]
    );
    assert!(Level::ALL.windows(2).all(|pair| pair[0] < pair[1]));
    for level in Level::ALL {
        assert_eq!(Level::parse(level.name()), Some(level));
        assert_eq!(level.to_string(), level.name());
    }
    for unknown in ["", "High", "none", "maximum", " low", "low "] {
        assert_eq!(Level::parse(unknown), None, "{unknown:?}");
    }
}

#[test]
fn an_unsupported_level_becomes_the_nearest_supported_one() {
    let pro = [Medium, High, Xhigh];
    assert_eq!(Off.nearest(&pro), Some(Medium));
    assert_eq!(Max.nearest(&pro), Some(Xhigh));
    assert_eq!(High.nearest(&pro), Some(High));
    // A tie goes to the higher level, so asking for some reasoning never
    // turns it off where a level above is as near.
    let gap = [Off, Low, Medium, High, Max];
    assert_eq!(Xhigh.nearest(&gap), Some(Max));
    assert_eq!(Minimal.nearest(&gap), Some(Low));
    assert_eq!(Low.nearest(&[]), None);
}

#[test]
fn a_level_is_sent_only_where_the_levels_are_known() {
    let levels = [Low, Medium, High];
    let applied = |requested, sent| Applied { requested, sent };
    assert_eq!(
        apply(Some(Max), Some(&levels)),
        applied(Some(Max), Some(High))
    );
    assert_eq!(
        apply(Some(Medium), Some(&levels)),
        applied(Some(Medium), Some(Medium))
    );
    // Nothing asked for, nothing sent: the model's default applies.
    assert_eq!(apply(None, Some(&levels)), applied(None, None));
    // A model without levels, or one whose levels are unknown, gets none.
    assert_eq!(apply(Some(High), Some(&[])), applied(Some(High), None));
    assert_eq!(apply(Some(High), None), applied(Some(High), None));
}
