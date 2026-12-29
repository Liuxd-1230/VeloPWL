//! Dense MNA assembly matrix + Gaussian elimination with partial pivoting.

#[derive(Clone, Debug)]
pub struct MnaSystem {
    pub n: usize,
    pub a: Vec<f64>, // row-major n x n
    pub z: Vec<f64>,
}

impl MnaSystem {
    pub fn new(n: usize) -> Self {
        Self {
            n,
            a: vec![0.0; n * n],
            z: vec![0.0; n],
        }
    }
    pub fn add(&mut self, r: usize, c: usize, v: f64) {
        self.a[r * self.n + c] += v;
    }
    pub fn rhs(&mut self, r: usize, v: f64) {
        self.z[r] += v;
    }

    /// Solve A x = z. Returns None when singular / non-finite.
    pub fn solve(&self) -> Option<Vec<f64>> {
        let n = self.n;
        let mut a = self.a.clone();
        let mut b = self.z.clone();
        for k in 0..n {
            let mut piv = k;
            let mut best = a[k * n + k].abs();
            for i in (k + 1)..n {
                let v = a[i * n + k].abs();
                if v > best {
                    best = v;
                    piv = i;
                }
            }
            if !(best > 1e-30) {
                return None;
            }
            if piv != k {
                for j in 0..n {
                    a.swap(k * n + j, piv * n + j);
                }
                b.swap(k, piv);
            }
            let p = a[k * n + k];
            for i in (k + 1)..n {
                let f = a[i * n + k] / p;
                if f == 0.0 {
                    continue;
                }
                a[i * n + k] = 0.0;
                for j in (k + 1)..n {
                    a[i * n + j] -= f * a[k * n + j];
                }
                b[i] -= f * b[k];
            }
        }
        let mut x = vec![0.0; n];
        for i in (0..n).rev() {
            let mut s = b[i];
            for j in (i + 1)..n {
                s -= a[i * n + j] * x[j];
            }
            x[i] = s / a[i * n + i];
            if !x[i].is_finite() {
                return None;
            }
        }
        Some(x)
    }
}

/// Stamp a conductance g between two oriented node variables (ground = None).
pub fn stamp_conductance(m: &mut MnaSystem, a: Option<usize>, b: Option<usize>, g: f64) {
    if let Some(i) = a {
        m.add(i, i, g);
    }
    if let Some(j) = b {
        m.add(j, j, g);
    }
    if let (Some(i), Some(j)) = (a, b) {
        m.add(i, j, -g);
        m.add(j, i, -g);
    }
}
