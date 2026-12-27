//! Only the PNG for a visible glyph is decoded. Assets and matching rules come
//! from the same packages as TrayMenu, see assets.mjs and icons.LICENSE.
use super::palette::Colors;
use crate::modules::ai::{
    chat::TrayTaskModel,
    domain::{AiIcon, AiIconSource},
};
use image::{GrayImage, Luma, Rgba, RgbaImage};
use regex::{RegexSet, RegexSetBuilder};
use std::collections::HashMap;

#[derive(serde::Deserialize)]
struct Index<'a> {
    #[serde(borrow)]
    names: Vec<&'a str>,
    offsets: Vec<usize>,
    rules: Vec<(&'a str, Vec<String>)>,
}

pub(super) struct Icons {
    index: Index<'static>,
    brands: HashMap<String, &'static str>,
    matching: Option<RegexSet>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Choice<'a> {
    Brand(&'a str),
    Svg(&'a str),
    Url(&'a str),
    Initial,
}

fn brand_key(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '-' | '_' | '.'))
        .collect::<String>()
        .to_lowercase()
}

impl Icons {
    pub fn load() -> Option<Self> {
        let index: Index<'static> = serde_json::from_str(include_str!("icons.json")).ok()?;
        let brands = index
            .names
            .iter()
            .filter(|name| !name.starts_with('@'))
            .map(|name| (brand_key(name), *name))
            .collect();
        Some(Self {
            index,
            brands,
            matching: None,
        })
    }

    pub fn tile(&self, name: &str) -> Option<RgbaImage> {
        let i = self.index.names.iter().position(|n| *n == name)?;
        let bytes =
            include_bytes!("icons.bin").get(self.index.offsets[i]..self.index.offsets[i + 1])?;
        image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
            .ok()
            .map(|img| img.into_rgba8())
    }

    fn auto(&mut self, id: &str) -> Option<&'static str> {
        for part in id.trim().rsplit('/').filter(|s| !s.is_empty()) {
            for key in [part, part.split(['-', '.', ':']).next().unwrap_or_default()] {
                if let Some(name) = self.brands.get(&brand_key(key)) {
                    return Some(name);
                }
            }
            if self.matching.is_none() {
                self.matching = RegexSetBuilder::new(
                    self.index
                        .rules
                        .iter()
                        .map(|(_, patterns)| patterns.join("|")),
                )
                .case_insensitive(true)
                .build()
                .ok();
            }
            if let Some(i) = self.matching.as_ref()?.matches(part).iter().next() {
                return Some(self.index.rules[i].0);
            }
        }
        None
    }

    pub fn choose<'a>(&mut self, model: &'a TrayTaskModel) -> Choice<'a> {
        fn saved(icon: &AiIcon) -> Choice<'_> {
            match icon.source {
                AiIconSource::Lobe => Choice::Brand(&icon.value),
                AiIconSource::Svg => Choice::Svg(&icon.value),
                AiIconSource::Url => Choice::Url(&icon.value),
            }
        }
        if let Some(icon) = model.icon.as_ref() {
            return saved(icon);
        }
        if let Some(name) = self.auto(&model.model_id) {
            return Choice::Brand(name);
        }
        model.provider_icon.as_ref().map_or(Choice::Initial, saved)
    }
}

pub(super) fn initial(id: &str) -> String {
    id.trim()
        .rsplit('/')
        .find(|part| !part.is_empty())
        .and_then(|part| part.chars().next())
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_default()
}

// Same UTF-16 seed, paths, transforms and overlay blend as boring-avatars' marble variant.
pub(super) fn avatar(id: &str, theme: Colors) -> RgbaImage {
    let hash = id
        .encode_utf16()
        .fold(0i32, |n, c| n.wrapping_mul(31).wrapping_add(c as i32))
        .unsigned_abs() as u64;
    let mut colors = [
        theme.avatar0,
        theme.avatar1,
        theme.avatar2,
        theme.avatar3,
        theme.avatar4,
    ];
    if let Some(seed) = id
        .strip_prefix("subagent:")
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        for (color, six) in colors.iter_mut().zip(seed.as_bytes().chunks_exact(6)) {
            if let Ok(hex) = std::str::from_utf8(six)
                && let Ok(value) = u32::from_str_radix(hex, 16)
            {
                *color = value;
            }
        }
    }
    let color = |i: u64| colors[((hash + i) % 5) as usize].to_be_bytes();
    const SIZE: u32 = 34;
    const SCALE: f32 = SIZE as f32 / 80.;
    let layer = |index: u64, path: &[(f32, f32)]| {
        let n = hash * (index + 1);
        let value = |n0: u64, modulus: u64, digit: u64| {
            let v = (n0 % modulus) as f32;
            if (n0 / digit).is_multiple_of(2) {
                -v
            } else {
                v
            }
        };
        let (s, c) = value(n, 360, 10).to_radians().sin_cos();
        let factor = 1.2 + ((3 * hash) % 4) as f32 / 10.;
        let points: Vec<_> = path
            .iter()
            .map(|&(x, y)| {
                let x = x * factor - 40.;
                let y = y * factor - 40.;
                (
                    (x * c - y * s + 40. + value(n, 8, 10)) * SCALE,
                    (x * s + y * c + 40. + value(n, 8, 100)) * SCALE,
                )
            })
            .collect();
        let mask = GrayImage::from_fn(SIZE, SIZE, |x, y| {
            let (x, y) = (x as f32 + 0.5, y as f32 + 0.5);
            let mut inside = false;
            for (&(u, v), &(p, q)) in points.iter().zip(points.iter().cycle().skip(1)) {
                if (v > y) != (q > y) && x < (p - u) * (y - v) / (q - v) + u {
                    inside = !inside;
                }
            }
            Luma([if inside { 255 } else { 0 }])
        });
        image::imageops::blur(&mask, 7. * SCALE)
    };
    let normal = layer(
        1,
        &[
            (32.414, 59.35),
            (50.376, 70.5),
            (72.5, 70.5),
            (72.5, -0.5),
            (33.728, -0.5),
            (26.5, 13.381),
            (45.557, 40.461),
        ],
    );
    let overlay = layer(
        2,
        &[
            (22.216, 24.),
            (0., 46.75),
            (14.108, 84.879),
            (78., 86.),
            (74.919, 26.724),
            (52.541, 30.729),
            (65.513, 50.915),
            (42.163, 78.31),
        ],
    );
    let (base, first, second) = (color(0), color(1), color(2));
    RgbaImage::from_fn(SIZE, SIZE, |x, y| {
        let blend = |i: usize| {
            let a = normal[(x, y)][0] as f32 / 255.;
            let b = overlay[(x, y)][0] as f32 / 255.;
            let background = base[i] as f32 * (1. - a) + first[i] as f32 * a;
            let channel = second[i] as f32;
            let top = if background < 127.5 {
                2. * background * channel / 255.
            } else {
                255. - 2. * (255. - background) * (255. - channel) / 255.
            };
            (background * (1. - b) + top * b).round() as u8
        };
        let distance = (x as f32 - 16.5).hypot(y as f32 - 16.5);
        Rgba([
            blend(1),
            blend(2),
            blend(3),
            ((17.5 - distance) * 255.) as u8,
        ])
    })
}

#[cfg(test)]
mod tests {
    use super::super::palette::{DARK, LIGHT};
    use super::*;
    #[test]
    fn saved_then_automatic_then_provider_then_initial() {
        let mut icons = Icons::load().unwrap();
        let mut model = TrayTaskModel {
            model_id: "openai/claude-sonnet-4".into(),
            display_name: String::new(),
            icon: Some(AiIcon {
                source: AiIconSource::Lobe,
                value: "Gemini".into(),
            }),
            provider_icon: Some(AiIcon {
                source: AiIconSource::Lobe,
                value: "Meta".into(),
            }),
        };
        assert_eq!(icons.choose(&model), Choice::Brand("Gemini"));
        model.icon = None;
        assert_eq!(icons.choose(&model), Choice::Brand("Claude"));
        model.model_id = "router/gpt-5".into();
        assert_eq!(icons.choose(&model), Choice::Brand("OpenAI"));
        model.model_id = "custom/demo".into();
        assert_eq!(icons.choose(&model), Choice::Brand("Meta"));
        model.provider_icon = None;
        assert_eq!(icons.choose(&model), Choice::Initial);
        assert_eq!(initial(&model.model_id), "D");
        assert!(model.icon.is_none());
    }

    #[test]
    fn every_indexed_asset_decodes_and_avatar_ids_are_stable() {
        let icons = Icons::load().unwrap();
        for name in &icons.index.names {
            let image = icons.tile(name).unwrap();
            assert_eq!(image.dimensions(), (36, 36));
            assert!(image.pixels().any(|p| p[3] > 0), "{name}");
        }
        // A filled Lucide outline obscures the bot face and settings gear.
        for glyph in ["@Bot", "@Settings", "@Monitor"] {
            assert_eq!(icons.tile(glyph).unwrap()[(18, 18)][3], 0, "{glyph}");
        }
        assert_eq!(icons.tile("@Square").unwrap()[(18, 18)][3], 255);
        let id = format!("subagent:{}", "0123456789abcdef".repeat(4));
        assert_eq!(avatar(&id, LIGHT), avatar(&id, DARK));
        assert_ne!(avatar("old", LIGHT), avatar("old", DARK));
        assert_ne!(avatar("old", LIGHT), avatar("new", LIGHT));
        assert_eq!(avatar(&id, LIGHT)[(0, 0)][3], 0);
    }
}
