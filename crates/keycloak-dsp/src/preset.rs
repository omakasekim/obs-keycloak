use crate::params::{HybridBase, Mode, Params, TriggerSource};

/// Ready-made settings, so that nobody has to know what a window or a look-ahead is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum ProtectionPreset {
    /// For quiet keyboards: a key is covered for a shorter time, so even less of a voice is touched.
    Light = 0,
    /// For most keyboards.
    Balanced = 1,
    /// For loud keyboards that click and ring, and for whoever would rather lose a little voice than a key.
    MaximumPrivacy = 2,
    /// Whatever the single settings say.
    Custom = 3,
}

impl ProtectionPreset {
    pub const ALL: [Self; 4] = [Self::Balanced, Self::MaximumPrivacy, Self::Light, Self::Custom];

    /// A number that is none of these means `Balanced`.
    pub fn from_raw(raw: i64) -> Self {
        match raw {
            0 => Self::Light,
            2 => Self::MaximumPrivacy,
            3 => Self::Custom,
            _ => Self::Balanced,
        }
    }

    /// How long a key sounds, how far the engine looks ahead, both in milliseconds, and how sensitive the ear is.
    /// None for `Custom`, which decides nothing.
    pub fn values(self) -> Option<(f32, f32, f32)> {
        match self {
            Self::Light => Some((45.0, 250.0, 0.35)),
            Self::Balanced => Some((60.0, 250.0, 0.5)),
            Self::MaximumPrivacy => Some((90.0, 300.0, 0.7)),
            Self::Custom => None,
        }
    }

    /// The settings of this preset on top of `p`. Every preset takes a key out and puts nothing in its place, which
    /// hides most, and listens to the helper and the ear. What a preset does not decide stays as it is in `p`: the
    /// sensitivity, how strict it is beside a voice, the shield for passwords, bypass and test.
    #[must_use]
    pub fn apply(self, p: Params) -> Params {
        let Some((window_ms, lookahead_ms, _)) = self.values() else {
            return p;
        };
        let d = Params::default();
        Params {
            mode: Mode::Mute,
            hybrid_base: HybridBase::Uniform,
            source: TriggerSource::Both,
            window_ms,
            lookahead_ms,
            decoy_rate: d.decoy_rate,
            click_db: d.click_db,
            ..p
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_preset_decides_how_keys_are_hidden_and_leaves_the_rest() {
        let mine = Params {
            mode: Mode::Scramble,
            source: TriggerSource::Audio,
            sensitivity: 0.9,
            window_ms: 33.0,
            lookahead_ms: 20.0,
            strict: true,
            bypass: true,
            test: true,
            shield: false,
            ..Params::default()
        };
        assert_eq!(ProtectionPreset::Custom.apply(mine), mine);
        for preset in [
            ProtectionPreset::Light,
            ProtectionPreset::Balanced,
            ProtectionPreset::MaximumPrivacy,
        ] {
            let p = preset.apply(mine);
            let (window, lookahead, _) = preset.values().unwrap();
            assert_eq!((p.mode, p.source), (Mode::Mute, TriggerSource::Both));
            assert_eq!((p.window_ms, p.lookahead_ms), (window, lookahead));
            assert_eq!(
                (p.sensitivity, p.strict, p.bypass, p.test, p.shield),
                (0.9, true, true, true, false)
            );
            assert_eq!(p, p.limited());
        }
        // The one that is recommended is what the engine does when nobody sets anything.
        let d = Params::default();
        assert_eq!(ProtectionPreset::Balanced.apply(d), d);
        assert_eq!(ProtectionPreset::Balanced.values().unwrap().2, d.sensitivity);
    }

    #[test]
    fn each_preset_covers_more_than_the_one_before() {
        let of = |p: ProtectionPreset| p.values().unwrap();
        let (light, balanced, most) = (
            of(ProtectionPreset::Light),
            of(ProtectionPreset::Balanced),
            of(ProtectionPreset::MaximumPrivacy),
        );
        assert!(light.0 < balanced.0 && balanced.0 < most.0);
        assert!(light.1 <= balanced.1 && balanced.1 <= most.1);
        assert!(light.2 < balanced.2 && balanced.2 < most.2);
    }

    #[test]
    fn numbers_and_presets_go_back_and_forth() {
        for preset in ProtectionPreset::ALL {
            assert_eq!(ProtectionPreset::from_raw(preset as i64), preset);
        }
        assert_eq!(ProtectionPreset::from_raw(-1), ProtectionPreset::Balanced);
        assert_eq!(ProtectionPreset::from_raw(99), ProtectionPreset::Balanced);
    }
}
