//! What the settings page says the scan should read: which annotation families are in play,
//! and how deep a type chain may unfold.
//!
//! [`Prefs`] is the raw answer from the host — read once per scan, in `state`, the only layer
//! allowed to ask. [`Features`] is the resolved one everything below reads off the loaded config.
//! A value the host did not give, or gave unreadably, is the default: a scan never changes shape
//! because one field of the settings page went missing.

/// The depth a type chain unfolds to unless the page says otherwise — and the number the
/// official Apifox Helper uses for `#max.deep`.
pub const DEEPEST: usize = 10;

/// One settings page, as the host answered it. `None` means "no answer", which reads as default.
#[derive(Clone, Debug, Default)]
pub struct Prefs {
    pub jaxrs: Option<bool>,
    pub jackson: Option<bool>,
    pub gson: Option<bool>,
    pub fastjson: Option<bool>,
    pub swagger3: Option<bool>,
    pub swagger2: Option<bool>,
    pub validation: Option<bool>,
    pub paging: Option<bool>,
    pub max_deep: Option<f64>,
    pub rules: Option<String>,
}

impl Prefs {
    /// The global rules text, as written.
    pub fn rules(&self) -> &str {
        self.rules.as_deref().unwrap_or("")
    }
}

/// The switches a scan runs by. Everything recognises until the page turns it off.
#[derive(Clone, Debug)]
pub struct Features {
    pub jaxrs: bool,
    pub jackson: bool,
    pub gson: bool,
    pub fastjson: bool,
    pub swagger3: bool,
    pub swagger2: bool,
    pub validation: bool,
    pub paging: bool,
    pub max_deep: usize,
}

impl Default for Features {
    fn default() -> Self {
        Self {
            jaxrs: true,
            jackson: true,
            gson: true,
            fastjson: true,
            swagger3: true,
            swagger2: true,
            validation: true,
            paging: true,
            max_deep: DEEPEST,
        }
    }
}

impl Features {
    pub fn of(prefs: &Prefs) -> Self {
        Self {
            jaxrs: prefs.jaxrs.unwrap_or(true),
            jackson: prefs.jackson.unwrap_or(true),
            gson: prefs.gson.unwrap_or(true),
            fastjson: prefs.fastjson.unwrap_or(true),
            swagger3: prefs.swagger3.unwrap_or(true),
            swagger2: prefs.swagger2.unwrap_or(true),
            validation: prefs.validation.unwrap_or(true),
            paging: prefs.paging.unwrap_or(true),
            max_deep: clean_depth(prefs.max_deep),
        }
    }

    /// A depth written in a rules file (`#max.deep=20`). Unreadable text leaves the page in charge,
    /// so a typo costs the setting rather than silently unfolding one extra type.
    pub fn depth(text: &str) -> Option<usize> {
        text.trim().parse::<f64>().ok().and_then(whole_depth)
    }
}

/// A depth the page can be trusted with: a whole number between 1 and 64. Anything else is
/// the default, said no louder than a blank field.
fn clean_depth(value: Option<f64>) -> usize {
    value.and_then(whole_depth).unwrap_or(DEEPEST)
}

fn whole_depth(value: f64) -> Option<usize> {
    (value.fract() == 0.0 && (1.0..=64.0).contains(&value)).then_some(value as usize)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_said_is_everything_on() {
        let f = Features::of(&Prefs::default());
        assert!(f.jaxrs && f.jackson && f.gson && f.fastjson);
        assert!(f.swagger3 && f.swagger2 && f.validation && f.paging);
        assert_eq!(f.max_deep, DEEPEST);
    }

    #[test]
    fn a_depth_only_counts_as_a_whole_number_in_range() {
        assert_eq!(clean_depth(Some(3.0)), 3);
        assert_eq!(clean_depth(Some(64.0)), 64);
        assert_eq!(clean_depth(Some(0.0)), DEEPEST);
        assert_eq!(clean_depth(Some(65.0)), DEEPEST);
        assert_eq!(clean_depth(Some(2.5)), DEEPEST);
        assert_eq!(clean_depth(None), DEEPEST);
        assert_eq!(Features::depth("20"), Some(20));
        assert_eq!(Features::depth(" 3 "), Some(3));
        assert_eq!(Features::depth("0"), None);
        assert_eq!(Features::depth("65"), None);
        assert_eq!(Features::depth("two"), None, "a typo leaves the page in charge");
    }

    #[test]
    fn rules_default_to_empty() {
        assert_eq!(Prefs::default().rules(), "");
        let p = Prefs { rules: Some("ignore.field=traceId".into()), ..Default::default() };
        assert_eq!(p.rules(), "ignore.field=traceId");
    }
}
