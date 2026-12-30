//! Fast zero-dependency Radix-2 Cooley-Tukey FFT + uniform resampler for non-uniform PWL waveforms.

export interface FftResult {
  freqHz: number[];
  magDb: number[];
  magLinear: number[];
  dcValue: number;
  fundamentalHz: number | null;
  fundamentalAmp: number;
  fundamentalDb: number | null;
  thdPct: number | null;
  subharmonicHz: number | null;
  subharmonicRelDb: number | null;
  fsHz: number;
  nBins: number;
}

function radix2Fft(re: Float64Array, im: Float64Array): void {
  const n = re.length;
  // Bit-reversal permutation
  for (let i = 1, j = 0; i < n; i++) {
    let bit = n >> 1;
    while (j & bit) {
      j ^= bit;
      bit >>= 1;
    }
    j ^= bit;
    if (i < j) {
      const tr = re[i];
      re[i] = re[j];
      re[j] = tr;
      const ti = im[i];
      im[i] = im[j];
      im[j] = ti;
    }
  }
  for (let len = 2; len <= n; len <<= 1) {
    const half = len >> 1;
    const ang = (-2 * Math.PI) / len;
    const wLenRe = Math.cos(ang);
    const wLenIm = Math.sin(ang);
    for (let i = 0; i < n; i += len) {
      let wRe = 1;
      let wIm = 0;
      for (let j = 0; j < half; j++) {
        const uRe = re[i + j];
        const uIm = im[i + j];
        const vRe = re[i + j + half] * wRe - im[i + j + half] * wIm;
        const vIm = re[i + j + half] * wIm + im[i + j + half] * wRe;
        re[i + j] = uRe + vRe;
        im[i + j] = uIm + vIm;
        re[i + j + half] = uRe - vRe;
        im[i + j + half] = uIm - vIm;
        const nextWRe = wRe * wLenRe - wIm * wLenIm;
        wIm = wRe * wLenIm + wIm * wLenRe;
        wRe = nextWRe;
      }
    }
  }
}

export function computeFftSpectrum(t: number[], y: number[], targetN = 2048): FftResult | null {
  if (t.length < 8 || y.length !== t.length) return null;
  const t0 = t[0];
  const span = t[t.length - 1] - t0;
  if (!(span > 0)) return null;

  // Power-of-two size
  let n = 256;
  while (n < targetN && n < 8192) n <<= 1;

  // Linearly resample non-uniform event-driven PWL waveform onto exact uniform grid
  const dt = span / n;
  const fsHz = 1 / dt;
  const sampled = new Float64Array(n);
  let src = 0;
  let sum = 0;
  for (let k = 0; k < n; k++) {
    const tk = t0 + k * dt;
    while (src + 1 < t.length - 1 && t[src + 1] < tk) src++;
    const tA = t[src];
    const tB = t[src + 1];
    const yA = y[src];
    const yB = y[src + 1];
    const val = tB > tA + 1e-18 ? yA + ((tk - tA) / (tB - tA)) * (yB - yA) : yA;
    sampled[k] = val;
    sum += val;
  }
  const dcValue = sum / n;

  // Remove DC + apply Hann window (coherent gain = 0.5)
  const re = new Float64Array(n);
  const im = new Float64Array(n);
  for (let k = 0; k < n; k++) {
    const win = 0.5 * (1 - Math.cos((2 * Math.PI * k) / n));
    re[k] = (sampled[k] - dcValue) * win;
  }

  radix2Fft(re, im);

  const half = n >> 1;
  const df = fsHz / n;
  const freqHz: number[] = [];
  const magLinear: number[] = [];
  const magDb: number[] = [];

  // Single-sided amplitude scaling accounting for Hann window coherent gain (0.5 -> factor 4/N)
  const scale = 4 / n;
  let peakBin = 1;
  let peakAmp = 0;

  for (let k = 1; k < half; k++) {
    const amp = Math.hypot(re[k], im[k]) * scale;
    const f = k * df;
    freqHz.push(f);
    magLinear.push(amp);
    magDb.push(20 * Math.log10(Math.max(amp, 1e-12)));
    if (amp > peakAmp) {
      peakAmp = amp;
      peakBin = k;
    }
  }

  const fundamentalHz = peakAmp > 1e-9 ? peakBin * df : null;
  const fundamentalDb = peakAmp > 1e-9 ? 20 * Math.log10(peakAmp) : null;

  // Compute THD over harmonics 2..7
  let thdPct: number | null = null;
  let subharmonicHz: number | null = null;
  let subharmonicRelDb: number | null = null;

  if (fundamentalHz && peakAmp > 1e-9) {
    let harmPow = 0;
    // Hann main lobe occupies peakBin ± 2. Harmonic windows must stay outside it
    // so a low-bin fundamental (1–2 cycles) cannot leak into the 2nd-harmonic search.
    const fundLo = peakBin - 2;
    const fundHi = peakBin + 2;
    for (let h = 2; h <= 7; h++) {
      const center = peakBin * h;
      if (center >= half - 1) break;
      let best = 0;
      let resolved = false;
      for (let b = Math.max(1, center - 1); b <= Math.min(half - 1, center + 1); b++) {
        if (b >= fundLo && b <= fundHi) continue;
        resolved = true;
        best = Math.max(best, magLinear[b - 1]);
      }
      if (resolved) harmPow += best * best;
    }
    thdPct = (Math.sqrt(harmPow) / peakAmp) * 100;

    // Check half-frequency subharmonic spur around f1 / 2 (strictly outside Hann main lobe [peakBin-2, peakBin+2])
    if (peakBin >= 4) {
      const halfBin = Math.round(peakBin / 2);
      let subAmp = 0;
      const lo = Math.max(1, halfBin - 1);
      const hi = Math.min(peakBin - 2, halfBin + 1);
      for (let b = lo; b <= hi; b++) {
        subAmp = Math.max(subAmp, magLinear[b - 1]);
      }
      if (lo <= hi) {
        subharmonicHz = halfBin * df;
        subharmonicRelDb = 20 * Math.log10(Math.max(subAmp, 1e-12) / peakAmp);
      }
    }
  }

  return {
    freqHz,
    magDb,
    magLinear,
    dcValue,
    fundamentalHz,
    fundamentalAmp: peakAmp,
    fundamentalDb,
    thdPct,
    subharmonicHz,
    subharmonicRelDb,
    fsHz,
    nBins: half - 1,
  };
}
