//! HeAP's sparse system `A x = rhs` and a Jacobi-preconditioned conjugate
//! gradient solver following Eigen's `ConjugateGradient<_, Lower | Upper>`.

/// A square sparse system built column by column.
pub struct EquationSystem {
    /// `cols[c]` holds `(row, value)` sorted by row.
    pub cols: Vec<Vec<(u32, f64)>>,
    /// The right-hand side.
    pub rhs: Vec<f64>,
}

impl EquationSystem {
    /// A zero `n` by `n` system.
    pub fn new(n: usize) -> Self {
        EquationSystem {
            cols: vec![Vec::new(); n],
            rhs: vec![0.0; n],
        }
    }

    /// `A[row][col] += val`.
    pub fn add_coeff(&mut self, row: u32, col: u32, val: f64) {
        let c = &mut self.cols[col as usize];
        match c.binary_search_by_key(&row, |e| e.0) {
            Ok(i) => c[i].1 += val,
            Err(i) => c.insert(i, (row, val)),
        }
    }

    /// `rhs[row] += val`.
    pub fn add_rhs(&mut self, row: u32, val: f64) {
        self.rhs[row as usize] += val;
    }

    /// `out = Aᵀ p` as Eigen's row-major sparse product computes it (the
    /// solver reads the column-major matrix through a transpose): per row, two
    /// fused multiply-add accumulators over alternate entries.
    fn mul(&self, p: &[f64], out: &mut [f64]) {
        for (i, col) in self.cols.iter().enumerate() {
            let (mut a, mut b) = (0.0f64, 0.0f64);
            let mut it = col.chunks(2);
            for pair in &mut it {
                a = pair[0].1.mul_add(p[pair[0].0 as usize], a);
                if let Some(e) = pair.get(1) {
                    b = e.1.mul_add(p[e.0 as usize], b);
                }
            }
            out[i] = a + b;
        }
    }

    /// Solve in place from the guess in `x`, to relative residual `tolerance`,
    /// at most `2n` iterations.
    pub fn solve(&self, x: &mut [f64], tolerance: f64) {
        let n = x.len();
        if n == 0 {
            return;
        }
        assert_eq!(n, self.cols.len());
        let inv_diag: Vec<f64> = self
            .cols
            .iter()
            .enumerate()
            .map(
                |(j, col)| match col.binary_search_by_key(&(j as u32), |e| e.0) {
                    Ok(i) if col[i].1 != 0.0 => 1.0 / col[i].1,
                    _ => 1.0,
                },
            )
            .collect();
        let dot = eigen_dot;
        let rhs_norm2 = eigen_squared_norm(&self.rhs);
        if rhs_norm2 == 0.0 {
            x.fill(0.0);
            return;
        }
        let mut tmp = vec![0.0; n];
        self.mul(x, &mut tmp);
        let mut residual: Vec<f64> = self.rhs.iter().zip(&tmp).map(|(b, ax)| b - ax).collect();
        let threshold = (tolerance * tolerance * rhs_norm2).max(f64::MIN_POSITIVE);
        if eigen_squared_norm(&residual) < threshold {
            return;
        }
        let mut p: Vec<f64> = residual.iter().zip(&inv_diag).map(|(r, d)| r * d).collect();
        let mut z = vec![0.0; n];
        let mut abs_new = dot(&residual, &p);
        for _ in 0..2 * n {
            self.mul(&p, &mut tmp);
            let alpha = abs_new / dot(&p, &tmp);
            for i in 0..n {
                x[i] += alpha * p[i];
                residual[i] -= alpha * tmp[i];
            }
            if eigen_squared_norm(&residual) < threshold {
                break;
            }
            for i in 0..n {
                z[i] = residual[i] * inv_diag[i];
            }
            let abs_old = abs_new;
            abs_new = dot(&residual, &z);
            let beta = abs_new / abs_old;
            for i in 0..n {
                p[i] = z[i] + beta * p[i];
            }
        }
    }
}

/// `a.dot(b)` as Eigen 5 evaluates it on a two-lane (NEON) target: four
/// packet accumulators fed by fused multiply-adds, then a fused scalar tail.
fn eigen_dot(a: &[f64], b: &[f64]) -> f64 {
    let n = a.len();
    let pk = |k: usize| [a[k] * b[k], a[k + 1] * b[k + 1]];
    let fma = |acc: [f64; 2], k: usize| {
        [
            a[k].mul_add(b[k], acc[0]),
            a[k + 1].mul_add(b[k + 1], acc[1]),
        ]
    };
    let add = |x: [f64; 2], y: [f64; 2]| [x[0] + y[0], x[1] + y[1]];
    if n < 2 {
        if n == 0 {
            return 0.0;
        }
        return a[0] * b[0];
    }
    let packet_end = n & !1;
    let quad_end = n / 8 * 8;
    let num_packets = n / 2;
    let num_rem = (packet_end - quad_end) / 2;
    let mut p0 = pk(0);
    let mut p1 = if num_packets >= 2 { pk(2) } else { [0.0; 2] };
    let mut p2 = if num_packets >= 3 { pk(4) } else { [0.0; 2] };
    if num_packets >= 4 {
        let mut p3 = pk(6);
        let mut k = 8;
        while k < quad_end {
            p0 = fma(p0, k);
            p1 = fma(p1, k + 2);
            p2 = fma(p2, k + 4);
            p3 = fma(p3, k + 6);
            k += 8;
        }
        if num_rem >= 1 {
            p0 = fma(p0, quad_end);
        }
        if num_rem >= 2 {
            p1 = fma(p1, quad_end + 2);
        }
        if num_rem == 3 {
            p2 = fma(p2, quad_end + 4);
        }
        p2 = add(p2, p3);
    }
    if num_packets >= 3 {
        p1 = add(p1, p2);
    }
    if num_packets >= 2 {
        p0 = add(p0, p1);
    }
    let mut r = p0[0] + p0[1];
    for k in packet_end..n {
        r = a[k].mul_add(b[k], r);
    }
    r
}

/// `v.squaredNorm()` as Eigen's vectorised sum reduction evaluates it on a
/// two-lane target: two packet accumulators, unfused.
fn eigen_squared_norm(v: &[f64]) -> f64 {
    let n = v.len();
    let sq = |k: usize| [v[k] * v[k], v[k + 1] * v[k + 1]];
    if n < 2 {
        return v.first().map_or(0.0, |x| x * x);
    }
    let end2 = n / 4 * 4;
    let end = n & !1;
    let mut r0 = sq(0);
    if end > 2 {
        let mut r1 = sq(2);
        let mut k = 4;
        while k < end2 {
            let (a, b) = (sq(k), sq(k + 2));
            r0 = [r0[0] + a[0], r0[1] + a[1]];
            r1 = [r1[0] + b[0], r1[1] + b[1]];
            k += 4;
        }
        r0 = [r0[0] + r1[0], r0[1] + r1[1]];
        if end > end2 {
            let a = sq(end2);
            r0 = [r0[0] + a[0], r0[1] + a[1]];
        }
    }
    let mut r = r0[0] + r0[1];
    for x in &v[end..] {
        r += x * x;
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solves_spd_system() {
        // A 1-D chain anchored at both ends: x_i = i + 1 for i in 0..4 with
        // anchors 0 and 5.
        let n = 4;
        let mut es = EquationSystem::new(n);
        for i in 0..n as u32 {
            es.add_coeff(i, i, 2.0);
            if i > 0 {
                es.add_coeff(i, i - 1, -1.0);
            }
            if i + 1 < n as u32 {
                es.add_coeff(i, i + 1, -1.0);
            }
        }
        es.add_rhs(n as u32 - 1, 5.0);
        let mut x = vec![0.0; n];
        es.solve(&mut x, 1e-10);
        for (i, v) in x.iter().enumerate() {
            assert!((v - (i as f64 + 1.0)).abs() < 1e-6, "{x:?}");
        }
    }
}
