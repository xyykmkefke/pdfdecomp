use cassowary::strength::{MEDIUM, REQUIRED, WEAK};
use cassowary::WeightedRelation::*;
use cassowary::{Solver, Variable};

use crate::error::{PdfDecompError, Result};

#[derive(Debug, Clone)]
pub struct GapSolution {
    pub gaps: Vec<f32>,
    pub overflow: f32,
    pub absorbed: f32,
}

/// Compress vertical gaps between sibling paragraphs in a column to absorb a height
/// increase `delta_h`, using a 1-D Cassowary linear constraint system.
///
/// Constraints:
/// - each gap >= min_gap (required)
/// - each gap <= original gap (required; gaps never expand)
/// - sum(gaps) == sum(original) - delta_h (required, or n*min_gap when infeasible)
/// - gaps stay proportional to their original sizes (medium)
/// - gaps prefer their original sizes (weak)
pub fn solve_gaps(original_gaps: &[f32], min_gap: f32, delta_h: f32) -> Result<GapSolution> {
    let n = original_gaps.len();
    if n == 0 {
        return Ok(GapSolution {
            gaps: Vec::new(),
            overflow: delta_h.max(0.0),
            absorbed: 0.0,
        });
    }
    if delta_h <= 0.0 {
        return Ok(GapSolution {
            gaps: original_gaps.to_vec(),
            overflow: 0.0,
            absorbed: 0.0,
        });
    }
    let originals: Vec<f64> = original_gaps.iter().map(|g| (*g).max(0.0) as f64).collect();
    let min_gap = min_gap.max(0.0) as f64;
    let floors: Vec<f64> = originals
        .iter()
        .map(|g| (g * 0.65).max(min_gap))
        .collect();
    let total_original: f64 = originals.iter().sum();
    let requested = total_original - delta_h as f64;
    let floor: f64 = floors.iter().sum();
    let (target, overflow) = if requested < floor {
        (floor, floor - requested)
    } else {
        (requested, 0.0)
    };

    let vars: Vec<Variable> = (0..n).map(|_| Variable::new()).collect();
    let mut solver = Solver::new();
    let mut constraints = Vec::new();

    for (i, &var) in vars.iter().enumerate() {
        constraints.push(var |GE(REQUIRED)| floors[i]);
        constraints.push(var |LE(REQUIRED)| originals[i].max(floors[i]));
        constraints.push(var |EQ(WEAK)| originals[i]);
    }
    // Proportional compression: gap_i / orig_i == gap_j / orig_j.
    for i in 0..n.saturating_sub(1) {
        let oi = originals[i].max(1e-3);
        let oj = originals[i + 1].max(1e-3);
        constraints.push((vars[i] * (1.0 / oi) - vars[i + 1] * (1.0 / oj)) |EQ(MEDIUM)| 0.0);
    }
    // Sum of gaps equals target.
    let mut sum_expr = cassowary::Expression::from_constant(0.0);
    for &var in &vars {
        sum_expr = sum_expr + var;
    }
    constraints.push(sum_expr |EQ(REQUIRED)| target);

    solver
        .add_constraints(&constraints)
        .map_err(|e| PdfDecompError::Reflow(format!("cassowary add_constraints: {e:?}")))?;

    let gaps: Vec<f32> = vars
        .iter()
        .map(|v| solver.get_value(*v).max(0.0) as f32)
        .collect();
    let absorbed: f32 = originals
        .iter()
        .zip(gaps.iter())
        .map(|(o, g)| (*o as f32 - *g).max(0.0))
        .sum();
    Ok(GapSolution {
        gaps,
        overflow: overflow.max(0.0) as f32,
        absorbed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compresses_proportionally() {
        let sol = solve_gaps(&[20.0, 10.0, 10.0], 2.0, 8.0).unwrap();
        assert_eq!(sol.gaps.len(), 3);
        let sum: f32 = sol.gaps.iter().sum();
        assert!((sum - 32.0).abs() < 0.05, "sum={sum}");
        assert!(sol.gaps.iter().all(|g| *g >= 1.99));
        assert!(sol.overflow.abs() < 0.01);
    }

    #[test]
    fn reports_overflow_when_infeasible() {
        let sol = solve_gaps(&[5.0, 5.0], 4.0, 20.0).unwrap();
        assert!((sol.gaps.iter().sum::<f32>() - 8.0).abs() < 0.05);
        assert!(sol.overflow > 10.0);
    }
}
