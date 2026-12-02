//! Small dense matrices as lists of rows: what the modes of a line and the
//! checks of coupled matrices need. Every loop runs in the order of the
//! indices, so a matrix of three rows gives what the former fixed-size
//! code gave, to the last bit.

use crate::components::SquareMatrix;

/// A matrix of `n` rows of `n` zeros.
pub(crate) fn zeros(n: usize) -> SquareMatrix {
    vec![vec![0.0; n]; n]
}

/// The identity of size `n`.
pub(crate) fn identity(n: usize) -> SquareMatrix {
    let mut m = zeros(n);
    for (i, row) in m.iter_mut().enumerate() {
        row[i] = 1.0;
    }
    m
}

pub(crate) fn mat_mul(a: &[Vec<f64>], b: &[Vec<f64>]) -> SquareMatrix {
    let n = a.len();
    let mut c = zeros(n);
    for i in 0..n {
        for j in 0..n {
            c[i][j] = (0..n).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    c
}

pub(crate) fn transposed(a: &[Vec<f64>]) -> SquareMatrix {
    let n = a.len();
    let mut t = zeros(n);
    for i in 0..n {
        for j in 0..n {
            t[i][j] = a[j][i];
        }
    }
    t
}

/// Lower triangular S with m = S S^T; `None` when m is not positive
/// definite.
pub(crate) fn cholesky(m: &[Vec<f64>]) -> Option<SquareMatrix> {
    let n = m.len();
    let mut s = zeros(n);
    for i in 0..n {
        for j in 0..=i {
            let sum: f64 = (0..j).map(|k| s[i][k] * s[j][k]).sum();
            if i == j {
                let d = m[i][i] - sum;
                if !(d.is_finite() && d > 0.0) {
                    return None;
                }
                s[i][i] = d.sqrt();
            } else {
                s[i][j] = (m[i][j] - sum) / s[j][j];
            }
        }
    }
    Some(s)
}

/// Inverse of a lower triangular matrix.
pub(crate) fn lower_inverse(s: &[Vec<f64>]) -> SquareMatrix {
    let n = s.len();
    let mut inv = zeros(n);
    for col in 0..n {
        for i in col..n {
            let unit = if i == col { 1.0 } else { 0.0 };
            let sum: f64 = (col..i).map(|k| s[i][k] * inv[k][col]).sum();
            inv[i][col] = (unit - sum) / s[i][i];
        }
    }
    inv
}

/// Eigenvalues and eigenvectors (the columns of the second matrix) of a
/// symmetric matrix by cyclic Jacobi rotations [Golub, Van Loan]. Entries
/// that are exactly zero are left alone, so a block structure is kept.
pub(crate) fn jacobi(m: &[Vec<f64>]) -> (Vec<f64>, SquareMatrix) {
    let n = m.len();
    let mut a: SquareMatrix = m.to_vec();
    let mut v = identity(n);
    for _sweep in 0..60 {
        let mut off = 0.0;
        let mut diagonal = 0.0;
        for (p, row) in a.iter().enumerate() {
            for v in &row[p + 1..] {
                off += v * v;
            }
        }
        for (p, row) in a.iter().enumerate() {
            diagonal += row[p] * row[p];
        }
        if off <= 1e-32 * diagonal {
            break;
        }
        for p in 0..n {
            for q in p + 1..n {
                if a[p][q] == 0.0 {
                    continue;
                }
                let theta = (a[q][q] - a[p][p]) / (2.0 * a[p][q]);
                let sign = if theta < 0.0 { -1.0 } else { 1.0 };
                let t = sign / (theta.abs() + (theta * theta + 1.0).sqrt());
                let c = 1.0 / (t * t + 1.0).sqrt();
                let s = t * c;
                for row in a.iter_mut() {
                    let (x, y) = (row[p], row[q]);
                    row[p] = c * x - s * y;
                    row[q] = s * x + c * y;
                }
                for k in 0..n {
                    let (x, y) = (a[p][k], a[q][k]);
                    a[p][k] = c * x - s * y;
                    a[q][k] = s * x + c * y;
                }
                // The rotation makes this pair zero; write it so.
                a[p][q] = 0.0;
                a[q][p] = 0.0;
                for row in v.iter_mut() {
                    let (x, y) = (row[p], row[q]);
                    row[p] = c * x - s * y;
                    row[q] = s * x + c * y;
                }
            }
        }
    }
    ((0..n).map(|i| a[i][i]).collect(), v)
}

/// True when every row of `m` has `n` entries and there are `n` rows.
pub(crate) fn is_square(m: &[Vec<f64>], n: usize) -> bool {
    m.len() == n && m.iter().all(|row| row.len() == n)
}

/// The inverse of the square matrix `a` by Gauss-Jordan elimination with
/// partial pivoting; `None` when a pivot is below 1e-12 times the largest
/// entry (singular to rounding).
pub(crate) fn inverse(a: &[Vec<f64>]) -> Option<SquareMatrix> {
    let n = a.len();
    let scale = a.iter().flatten().fold(0.0_f64, |m, v| m.max(v.abs()));
    if n == 0 || scale.is_nan() || scale <= 0.0 {
        return None;
    }
    let mut m: SquareMatrix = a.to_vec();
    let mut inv = identity(n);
    for col in 0..n {
        let pivot = (col..n).max_by(|&i, &j| m[i][col].abs().total_cmp(&m[j][col].abs()))?;
        if m[pivot][col].is_nan() || m[pivot][col].abs() <= 1e-12 * scale {
            return None;
        }
        m.swap(col, pivot);
        inv.swap(col, pivot);
        let p = m[col][col];
        for j in 0..n {
            m[col][j] /= p;
            inv[col][j] /= p;
        }
        for i in 0..n {
            if i != col {
                let f = m[i][col];
                if f != 0.0 {
                    for j in 0..n {
                        m[i][j] -= f * m[col][j];
                        inv[i][j] -= f * inv[col][j];
                    }
                }
            }
        }
    }
    Some(inv)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jacobi_finds_the_eigenvalues_of_a_symmetric_matrix() {
        // Eigenvalues of the tridiagonal [2, 1] matrix of size n:
        // 2 + 2 cos(k pi / (n + 1)).
        for n in [1, 2, 3, 4, 6, 12] {
            let mut m = zeros(n);
            for i in 0..n {
                m[i][i] = 2.0;
                if i + 1 < n {
                    m[i][i + 1] = 1.0;
                    m[i + 1][i] = 1.0;
                }
            }
            let (mut lambda, v) = jacobi(&m);
            // m v = v diag(lambda).
            let mv = mat_mul(&m, &v);
            for i in 0..n {
                for j in 0..n {
                    assert!((mv[i][j] - v[i][j] * lambda[j]).abs() < 1e-13, "{n}");
                }
            }
            lambda.sort_by(f64::total_cmp);
            for (k, got) in lambda.iter().enumerate() {
                let theta = (n - k) as f64 * std::f64::consts::PI / (n + 1) as f64;
                let expected = 2.0 + 2.0 * theta.cos();
                assert!((got - expected).abs() < 1e-13, "{n}: {got} {expected}");
            }
        }
    }

    #[test]
    fn cholesky_and_the_inverse_of_its_factor() {
        let m = vec![
            vec![4.0, 1.0, 0.5, 0.2],
            vec![1.0, 3.0, 0.4, 0.1],
            vec![0.5, 0.4, 2.0, 0.3],
            vec![0.2, 0.1, 0.3, 1.5],
        ];
        let s = cholesky(&m).unwrap();
        let back = mat_mul(&s, &transposed(&s));
        let unit = mat_mul(&lower_inverse(&s), &s);
        for i in 0..4 {
            for j in 0..4 {
                assert!((back[i][j] - m[i][j]).abs() < 1e-14);
                assert!((unit[i][j] - f64::from(u8::from(i == j))).abs() < 1e-14);
            }
        }
        assert!(cholesky(&[vec![1.0, 2.0], vec![2.0, 1.0]]).is_none());
    }
}
