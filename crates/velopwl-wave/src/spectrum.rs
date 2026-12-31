use serde_json::{json, Value};
use std::f64::consts::TAU;

pub fn fft(t: &[f64], y: &[f64], target: usize) -> Value {
    if t.len() < 8 || t.len() != y.len() || t.windows(2).any(|w| w[1] < w[0]) {
        return Value::Null;
    }
    let span = t[t.len() - 1] - t[0];
    if span <= 0.0 {
        return Value::Null;
    }
    let n = target.clamp(256, 8192).next_power_of_two();
    let mut re = vec![0.; n];
    let mut im = vec![0.; n];
    let mut src = 0;
    for (k, v) in re.iter_mut().enumerate() {
        let time = t[0] + span * k as f64 / n as f64;
        while src + 2 < t.len() && t[src + 1] < time {
            src += 1;
        }
        let dt = t[src + 1] - t[src];
        *v = if dt > 1e-18 {
            y[src] + (time - t[src]) / dt * (y[src + 1] - y[src])
        } else {
            y[src]
        };
    }
    let dc = re.iter().sum::<f64>() / n as f64;
    for (k, v) in re.iter_mut().enumerate() {
        *v = (*v - dc) * 0.5 * (1.0 - (TAU * k as f64 / n as f64).cos());
    }
    // Iterative radix-2 butterflies in bit-reversed order.
    for i in 0..n {
        let j = i.reverse_bits() >> (usize::BITS - n.trailing_zeros());
        if i < j {
            re.swap(i, j);
        }
    }
    let mut width = 2;
    while width <= n {
        let half = width / 2;
        for j in 0..half {
            let (s, c) = (-TAU * j as f64 / width as f64).sin_cos();
            for a in (j..n).step_by(width) {
                let b = a + half;
                let x = c * re[b] - s * im[b];
                let y = s * re[b] + c * im[b];
                re[b] = re[a] - x;
                im[b] = im[a] - y;
                re[a] += x;
                im[a] += y;
            }
        }
        width *= 2;
    }
    let amp: Vec<_> = (1..n / 2).map(|i| re[i].hypot(im[i]) * 4. / n as f64).collect();
    let peak = amp
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .unwrap()
        .0
        + 1;
    let a = amp[peak - 1];
    let valid = a > 1e-9;
    let db = |v: f64| 20. * v.max(1e-12).log10();
    // Exclude the Hann main lobe from harmonic searches on short records.
    let mut power = 0.;
    for h in 2..=7 {
        let k = h * peak;
        if k >= n / 2 - 1 {
            break;
        }
        let best = (k - 1..=k + 1)
            .filter(|&i| i > peak + 2)
            .map(|i| amp[i - 1])
            .fold(0., f64::max);
        power += best * best;
    }
    let sub = valid && peak >= 4;
    let mid = peak.div_ceil(2);
    let sub_amp = if sub {
        (mid - 1..=(mid + 1).min(peak - 2))
            .map(|i| amp[i - 1])
            .fold(0., f64::max)
    } else {
        0.
    };
    json!({"freqHz":(1..n/2).map(|i|i as f64/span).collect::<Vec<_>>(),
 "magDb":amp.iter().copied().map(db).collect::<Vec<_>>(),"magLinear":amp,"dcValue":dc,
 "fundamentalHz":valid.then_some(peak as f64/span),"fundamentalAmp":a,"fundamentalDb":valid.then(||db(a)),
 "thdPct":valid.then(||power.sqrt()/a*100.),"subharmonicHz":sub.then_some(mid as f64/span),
 "subharmonicRelDb":sub.then(||db(sub_amp)-db(a)),"fsHz":n as f64/span,"nBins":n/2-1})
}
