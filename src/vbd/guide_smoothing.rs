//! Local velocity diffusion for the free cloth next to prescribed seam edges.
use super::VbdSolver;
use glam::DVec3;

const VELOCITY_BLEND: f64 = 0.35;

pub(crate) struct GuideSmoothing {
    rows: Vec<Vec<(usize, f64)>>,
}

impl GuideSmoothing {
    pub fn new(solver: &VbdSolver, guided: impl Iterator<Item = usize>) -> Self {
        let mesh = &solver.garment.mesh;
        let neighbors = &solver.world.topology.neighbors;
        let n = mesh.masses.len();
        let mut fixed: Vec<_> = mesh.pins.iter().map(Option::is_some).collect();
        let mut frontier: Vec<_> = guided.collect();
        for &v in &frontier {
            fixed[v] = true;
        }
        let mut nearby = vec![false; n];
        for _ in 0..2 {
            let mut next = Vec::new();
            for v in frontier {
                for &j in &neighbors[v] {
                    if !fixed[j] && !nearby[j] {
                        nearby[j] = true;
                        next.push(j);
                    }
                }
            }
            frontier = next;
        }

        let degree = |v: usize| neighbors[v].iter().filter(|&&j| nearby[j]).count();
        let rows = nearby
            .iter()
            .enumerate()
            .map(|(v, &selected)| {
                if !selected {
                    return Vec::new();
                }
                neighbors[v]
                    .iter()
                    .filter(|&&j| nearby[j])
                    .map(|&j| {
                        // Symmetric mass exchange, with each row's total weight <= VELOCITY_BLEND.
                        let mass = mesh.masses[v];
                        let exchange = VELOCITY_BLEND * mass.min(mesh.masses[j])
                            / degree(v).max(degree(j)) as f64;
                        (j, exchange / mass)
                    })
                    .collect()
            })
            .collect();
        Self { rows }
    }

    pub fn apply(&self, input: &[DVec3], output: &mut [DVec3]) {
        for (v, row) in self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| !row.is_empty())
        {
            let delta: DVec3 = row
                .iter()
                .map(|&(j, weight)| (input[j] - input[v]) * weight)
                .sum();
            output[v] = input[v] + delta;
        }
    }

    /// Offset table followed by (vertex index, f32 weight) entries.
    pub fn pack(&self) -> Vec<u32> {
        let mut offset = self.rows.len() + 1;
        let mut words = Vec::new();
        for row in &self.rows {
            words.push(offset as u32);
            offset += row.len() * 2;
        }
        words.push(offset as u32);
        for row in &self.rows {
            words.extend(
                row.iter()
                    .flat_map(|&(j, weight)| [j as u32, (weight as f32).to_bits()]),
            );
        }
        words
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{garment::GarmentTemplate, model::State};
    use std::sync::Arc;

    #[test]
    fn averages_free_velocities_near_guides_and_preserves_momentum() {
        let garment = Arc::new(GarmentTemplate::two_panel_demo().compile().unwrap());
        let State { x, v, .. } = garment.initial_state.clone();
        let mut state = State { x, v, time: 0.0 };
        let solver = VbdSolver::new(garment.clone(), None, &state).unwrap();
        let guide = garment.panels[0]
            .vertices
            .clone()
            .find(|&i| {
                garment.mesh.pins[i].is_none() && !solver.world.topology.neighbors[i].is_empty()
            })
            .unwrap();
        let smoothing = GuideSmoothing::new(&solver, std::iter::once(guide));
        let free = smoothing
            .rows
            .iter()
            .position(|row| !row.is_empty())
            .unwrap();
        state.v[free] = DVec3::Y;
        state.v[guide] = DVec3::X;
        let mut after = state.v.clone();
        smoothing.apply(&state.v, &mut after);
        assert_eq!(after[guide], state.v[guide]);
        assert_eq!(
            after[garment.panels[1].vertices.clone()],
            state.v[garment.panels[1].vertices.clone()]
        );
        assert!((0.0..1.0).contains(&after[free].y));
        assert!(smoothing.rows[free].iter().any(|&(j, _)| after[j].y > 0.0));
        let momentum = |velocity: &[DVec3]| -> DVec3 {
            velocity
                .iter()
                .zip(&garment.mesh.masses)
                .map(|(v, m)| v * *m)
                .sum()
        };
        let energy = |velocity: &[DVec3]| -> f64 {
            velocity
                .iter()
                .zip(&garment.mesh.masses)
                .map(|(v, m)| v.length_squared() * m)
                .sum()
        };
        assert!(momentum(&after).distance(momentum(&state.v)) < 1e-12);
        assert!(energy(&after) < energy(&state.v));
    }
}
