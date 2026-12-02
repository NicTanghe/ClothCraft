use super::{AvatarSizing, Measure};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    #[default]
    Adult,
    Children,
    Shoe,
    Cup,
}

impl Category {
    pub const ALL: [Self; 4] = [Self::Adult, Self::Children, Self::Shoe, Self::Cup];

    pub fn label(self) -> &'static str {
        match self {
            Self::Adult => "Adult",
            Self::Children => "Children",
            Self::Shoe => "Shoe",
            Self::Cup => "Cup",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Size {
    pub category: Category,
    pub label: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub targets_cm: BTreeMap<Measure, f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stature_cm: Option<f64>,
    /// Full bust minus underbust for this chart. Band size comes from the
    /// current underbust target or the current source underbust measurement.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cup_difference_cm: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SizeChart {
    pub name: String,
    pub sizes: Vec<Size>,
}

impl SizeChart {
    pub fn european() -> Self {
        let adult = (34..=48).step_by(2).enumerate().map(|(i, label)| {
            let increment = 4.0 * i as f64;
            Size {
                category: Category::Adult,
                label: label.to_string(),
                targets_cm: BTreeMap::from([
                    (Measure::Bust, 80. + increment),
                    (Measure::Waist, 64. + increment),
                    (Measure::Hips, 88. + increment),
                ]),
                stature_cm: None,
                cup_difference_cm: None,
            }
        });
        let children = [
            (104, 56, 53, 60),
            (116, 60, 55, 64),
            (128, 64, 58, 69),
            (140, 70, 61, 75),
            (152, 76, 65, 82),
            (164, 83, 69, 89),
        ]
        .into_iter()
        .map(|(height, chest, waist, hips)| Size {
            category: Category::Children,
            label: height.to_string(),
            targets_cm: BTreeMap::from([
                (Measure::Bust, chest as f64),
                (Measure::Waist, waist as f64),
                (Measure::Hips, hips as f64),
            ]),
            stature_cm: Some(height as f64),
            cup_difference_cm: None,
        });
        let shoes = (25..=48).map(|size| Size {
            category: Category::Shoe,
            label: size.to_string(),
            // Paris point last length, with an illustrative 15 mm allowance.
            targets_cm: BTreeMap::from([(Measure::Foot, f64::from(size) / 1.5 - 1.5)]),
            stature_cm: None,
            cup_difference_cm: None,
        });
        let cups = ["AA", "A", "B", "C", "D", "E", "F", "G"]
            .into_iter()
            .enumerate()
            .map(|(i, label)| Size {
                category: Category::Cup,
                label: label.into(),
                targets_cm: BTreeMap::new(),
                stature_cm: None,
                cup_difference_cm: Some(10. + i as f64 * 2.),
            });
        Self {
            name: "European starter".into(),
            sizes: adult.chain(children).chain(shoes).chain(cups).collect(),
        }
    }

    pub fn bundled() -> Vec<Self> {
        // Regional charts share the same editable starter body dimensions.
        // Size labels describe the chart convention, independent of anatomy.
        let european = Self::european();
        let regional = [
            ("United Kingdom & Ireland", Some(("UK", -28))),
            ("North America", Some(("US", -32))),
            ("Latin America", None),
            ("Africa", None),
            ("Middle East", None),
            ("East Asia", None),
            ("South Asia", None),
            ("Southeast Asia", None),
            ("Oceania", Some(("AU/NZ", -28))),
        ];
        let charts = regional
            .into_iter()
            .map(|(name, adult_labels)| {
                let mut chart = european.clone();
                chart.name = name.into();
                for row in &mut chart.sizes {
                    row.label = match row.category {
                        Category::Adult => match adult_labels {
                            Some((prefix, offset)) => format!(
                                "{prefix} {}",
                                row.label.parse::<i32>().expect("European size") + offset
                            ),
                            None => format!("Bust {:.0} cm", row.targets_cm[&Measure::Bust]),
                        },
                        Category::Children => format!("{} cm stature", row.label),
                        Category::Shoe => format!("{:.1} cm foot", row.targets_cm[&Measure::Foot]),
                        Category::Cup => format!("+{:.0} cm", row.cup_difference_cm.unwrap()),
                    };
                }
                if matches!(
                    name,
                    "North America" | "United Kingdom & Ireland" | "Oceania"
                ) {
                    let us = name == "North America";
                    chart.add_letter_cups(us);
                    if name != "Oceania" {
                        chart.add_labelled_shoes(us);
                    }
                }
                chart
            })
            .collect::<Vec<_>>();
        let mut bundled = vec![european];
        bundled.extend(charts);
        bundled
    }

    fn add_letter_cups(&mut self, us: bool) {
        let labels = if us {
            ["AA", "A", "B", "C", "D", "DD", "DDD", "G"]
        } else {
            ["AA", "A", "B", "C", "D", "DD", "E", "F"]
        };
        for (row, label) in self
            .sizes
            .iter_mut()
            .filter(|row| row.category == Category::Cup)
            .zip(labels)
        {
            row.label = format!("{label} (+{:.0} cm)", row.cup_difference_cm.unwrap());
        }
    }

    fn add_labelled_shoes(&mut self, us: bool) {
        // Approximate whole-size women's labels using the documented
        // heel-to-toe progression. Measured foot length remains available.
        let rows = (5..=15).map(|size| {
            let label = if us {
                format!("US women {size}")
            } else {
                format!("UK {}", f64::from(size) - 1.5)
            };
            let foot_cm = ((22.1 + f64::from(size - 5) * 0.85) * 10_f64).round() / 10.;
            Size {
                category: Category::Shoe,
                label,
                targets_cm: BTreeMap::from([(Measure::Foot, foot_cm)]),
                stature_cm: None,
                cup_difference_cm: None,
            }
        });
        self.sizes.extend(rows);
    }

    pub fn validate(&self) -> Result<(), String> {
        fn label(s: &str) -> bool {
            !s.trim().is_empty() && s.chars().count() <= 60 && !s.chars().any(char::is_control)
        }
        if !label(&self.name) || self.sizes.is_empty() || self.sizes.len() > 160 {
            return Err("A chart needs a name and 1 to 160 sizes".into());
        }
        let mut seen = BTreeSet::new();
        for row in &self.sizes {
            if !label(&row.label)
                || !seen.insert((row.category, &row.label))
                || row.targets_cm.values().any(|v| !(2.0..=300.0).contains(v))
                || row.stature_cm.is_some_and(|v| !(50.0..=260.0).contains(&v))
                || row
                    .cup_difference_cm
                    .is_some_and(|v| !(1.0..=50.0).contains(&v))
                || (row.targets_cm.is_empty()
                    && row.stature_cm.is_none()
                    && row.cup_difference_cm.is_none())
            {
                return Err(format!(
                    "Invalid or repeated {} size {}",
                    row.category.label(),
                    row.label
                ));
            }
        }
        Ok(())
    }
}

impl Size {
    pub fn apply(&self, draft: &mut AvatarSizing, source_height: f64) -> Result<(), String> {
        if matches!(self.category, Category::Adult | Category::Children) {
            draft.stature_m = self.stature_cm.map(|cm| cm * 0.01);
            // A new body size starts from its own defaults. It can be layered
            // with shoe and cup presets after selection.
            draft.targets_m.clear();
        }
        if let Some(difference) = self.cup_difference_cm {
            let band = draft
                .targets_m
                .get(&Measure::Underbust)
                .copied()
                .or_else(|| {
                    draft
                        .length(Measure::Underbust)
                        .map(|m| m * draft.stature_m.map_or(1., |h| h / source_height))
                })
                .ok_or("Place underbust anchors before applying a cup size")?;
            draft.targets_m.insert(Measure::Underbust, band);
            draft
                .targets_m
                .insert(Measure::Bust, band + difference * 0.01);
        }
        draft.targets_m.extend(
            self.targets_cm
                .iter()
                .map(|(&measure, &cm)| (measure, cm * 0.01)),
        );
        Ok(())
    }
}
