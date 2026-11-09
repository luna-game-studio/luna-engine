// luna.math: the transcendental `Math` functions written in JavaScript from basic arithmetic, a
// port of the Rust `libm` crate (FreeBSD msun, and CORE-MATH's cbrt) that luna's Rust modules
// use when they are platform-deterministic. Arithmetic and `Math.sqrt` round the same on every
// engine, so these give the same bits on every engine and target, and the same bits as the
// Rust functions. Where ECMA-262 fixes a result that C leaves different (`pow` of 1 and NaN or
// of ±1 and ±Infinity), they follow ECMA-262.
//
// Global code run in every script context after the pruning; the runtime takes the functions
// from `__luna_math` and exports them as `luna.math`.
(() => {
  "use strict";
  // The two 32-bit words of a double; every luna target is little-endian.
  const F = new Float64Array(1);
  const U = new Uint32Array(F.buffer);
  const I = new Int32Array(F.buffer);
  const bits = (hi, lo) => { U[1] = hi; U[0] = lo; return F[0]; };
  const withLow = (x, lo) => { F[0] = x; U[0] = lo; return F[0]; };
  const withHigh = (x, hi) => { F[0] = x; U[1] = hi; return F[0]; };
  const sqrt = Math.sqrt;

  const X1P1023 = bits(0x7fe00000, 0);
  const X1P_969 = bits(0x03600000, 0);
  const X1P24 = bits(0x41700000, 0);
  const X1P_24 = bits(0x3e700000, 0);
  const X1P54 = bits(0x43500000, 0);

  /** x * 2^n. */
  function scalbn(x, n) {
    if (n > 1023) {
      x *= X1P1023;
      n -= 1023;
      if (n > 1023) {
        x *= X1P1023;
        n -= 1023;
        if (n > 1023) n = 1023;
      }
    } else if (n < -1022) {
      // Toward 0 the prescaling keeps x normal, which avoids double rounding.
      x *= X1P_969;
      n += 969;
      if (n < -1022) {
        x *= X1P_969;
        n += 969;
        if (n < -1022) n = -1022;
      }
    }
    return x * bits((0x3ff + n) << 20, 0);
  }

  // ---- sin, cos, tan ----

  const S1 = -1.66666666666666324348e-01, S2 = 8.33333333332248946124e-03;
  const S3 = -1.98412698298579493134e-04, S4 = 2.75573137070700676789e-06;
  const S5 = -2.50507602534068634195e-08, S6 = 1.58969099521155010221e-10;

  function kSin(x, y, iy) {
    const z = x * x, w = z * z;
    const r = S2 + z * (S3 + z * S4) + z * w * (S5 + z * S6);
    const v = z * x;
    if (iy === 0) return x + v * (S1 + z * r);
    return x - ((z * (0.5 * y - v * r) - y) - v * S1);
  }

  const C1 = 4.16666666666666019037e-02, C2 = -1.38888888888741095749e-03;
  const C3 = 2.48015872894767294178e-05, C4 = -2.75573143513906633035e-07;
  const C5 = 2.08757232129817482790e-09, C6 = -1.13596475577881948265e-11;

  function kCos(x, y) {
    const z = x * x, w = z * z;
    const r = z * (C1 + z * (C2 + z * C3)) + w * w * (C4 + z * (C5 + z * C6));
    const hz = 0.5 * z;
    const v = 1.0 - hz;
    return v + (((1.0 - v) - hz) + (z * r - x * y));
  }

  const T = [
    3.33333333333334091986e-01, 1.33333333333201242699e-01, 5.39682539762260521377e-02,
    2.18694882948595424599e-02, 8.86323982359930005737e-03, 3.59207910759131235356e-03,
    1.45620945432529025516e-03, 5.88041240820264096874e-04, 2.46463134818469906812e-04,
    7.81794442939557092300e-05, 7.14072491382608190305e-05, -1.85586374855275456654e-05,
    2.59073051863633712884e-05,
  ];
  const PIO4 = 7.85398163397448278999e-01, PIO4_LO = 3.06161699786838301793e-17;

  function kTan(x, y, odd) {
    F[0] = x;
    const hx = U[1];
    const big = (hx & 0x7fffffff) >= 0x3fe59428; // |x| >= 0.6744
    if (big) {
      if (hx >>> 31) {
        x = -x;
        y = -y;
      }
      x = (PIO4 - x) + (PIO4_LO - y);
      y = 0.0;
    }
    const z = x * x, w = z * z;
    let r = T[1] + w * (T[3] + w * (T[5] + w * (T[7] + w * (T[9] + w * T[11]))));
    const v = z * (T[2] + w * (T[4] + w * (T[6] + w * (T[8] + w * (T[10] + w * T[12])))));
    const s = z * x;
    r = y + z * (s * (r + v) + y) + s * T[0];
    const ww = x + r;
    if (big) {
      const sg = 1.0 - 2.0 * odd;
      const vv = sg - 2.0 * (x + (r - ww * ww / (ww + sg)));
      return hx >>> 31 ? -vv : vv;
    }
    if (odd === 0) return ww;
    // -1/(x+r) has up to 2 ulp of error, so it is computed accurately.
    const w0 = withLow(ww, 0);
    const v0 = r - (w0 - x);
    const a = -1.0 / ww;
    const a0 = withLow(a, 0);
    return a0 + a * (1.0 + a0 * w0 + a0 * v0);
  }

  const TO_INT = 1.5 / 2.2204460492503131e-16;
  const INV_PIO2 = 6.36619772367581382433e-01;
  const PIO2_1 = 1.57079632673412561417e+00, PIO2_1T = 6.07710050650619224932e-11;
  const PIO2_2 = 6.07710050630396597660e-11, PIO2_2T = 2.02226624879595063154e-21;
  const PIO2_3 = 2.02226624871116645580e-21, PIO2_3T = 8.47842766036889956997e-32;

  // `remPio2` returns n and leaves the remainder of x by pi/2 in `Y0 + Y1`.
  let Y0 = 0, Y1 = 0;

  function medium(x, ix) {
    const fn = x * INV_PIO2 + TO_INT - TO_INT;
    const n = fn | 0;
    let r = x - fn * PIO2_1;
    let w = fn * PIO2_1T;
    let y0 = r - w;
    F[0] = y0;
    const ex = ix >> 20;
    if (ex - ((U[1] >>> 20) & 0x7ff) > 16) {
      let t = r;
      w = fn * PIO2_2;
      r = t - w;
      w = fn * PIO2_2T - ((t - r) - w);
      y0 = r - w;
      F[0] = y0;
      if (ex - ((U[1] >>> 20) & 0x7ff) > 49) {
        t = r;
        w = fn * PIO2_3;
        r = t - w;
        w = fn * PIO2_3T - ((t - r) - w);
        y0 = r - w;
      }
    }
    Y0 = y0;
    Y1 = (r - y0) - w;
    return n;
  }

  /** Reduces x (|x| above about pi/4) by pi/2: returns n, the remainder in `Y0 + Y1`. */
  function remPio2(x) {
    F[0] = x;
    const sign = U[1] >>> 31;
    const ix = U[1] & 0x7fffffff;
    if (ix <= 0x400f6a7a) { // |x| ~<= 5pi/4
      if ((ix & 0xfffff) === 0x921fb) return medium(x, ix); // |x| ~= pi/2 or 2pi/2
      if (ix <= 0x4002d97c) { // |x| ~<= 3pi/4
        if (sign === 0) {
          const z = x - PIO2_1;
          Y0 = z - PIO2_1T;
          Y1 = (z - Y0) - PIO2_1T;
          return 1;
        }
        const z = x + PIO2_1;
        Y0 = z + PIO2_1T;
        Y1 = (z - Y0) + PIO2_1T;
        return -1;
      }
      if (sign === 0) {
        const z = x - 2.0 * PIO2_1;
        Y0 = z - 2.0 * PIO2_1T;
        Y1 = (z - Y0) - 2.0 * PIO2_1T;
        return 2;
      }
      const z = x + 2.0 * PIO2_1;
      Y0 = z + 2.0 * PIO2_1T;
      Y1 = (z - Y0) + 2.0 * PIO2_1T;
      return -2;
    }
    if (ix <= 0x401c463b) { // |x| ~<= 9pi/4
      if (ix <= 0x4015fdbc) { // |x| ~<= 7pi/4
        if (ix === 0x4012d97c) return medium(x, ix); // |x| ~= 3pi/2
        if (sign === 0) {
          const z = x - 3.0 * PIO2_1;
          Y0 = z - 3.0 * PIO2_1T;
          Y1 = (z - Y0) - 3.0 * PIO2_1T;
          return 3;
        }
        const z = x + 3.0 * PIO2_1;
        Y0 = z + 3.0 * PIO2_1T;
        Y1 = (z - Y0) + 3.0 * PIO2_1T;
        return -3;
      }
      if (ix === 0x401921fb) return medium(x, ix); // |x| ~= 4pi/2
      if (sign === 0) {
        const z = x - 4.0 * PIO2_1;
        Y0 = z - 4.0 * PIO2_1T;
        Y1 = (z - Y0) - 4.0 * PIO2_1T;
        return 4;
      }
      const z = x + 4.0 * PIO2_1;
      Y0 = z + 4.0 * PIO2_1T;
      Y1 = (z - Y0) + 4.0 * PIO2_1T;
      return -4;
    }
    if (ix < 0x413921fb) return medium(x, ix); // |x| ~< 2^20 * pi/2
    if (ix >= 0x7ff00000) { // inf or NaN
      Y0 = Y1 = x - x;
      return 0;
    }
    // z = scalbn(|x|, -ilogb(x) + 23), cut into 24-bit pieces.
    let z = bits((U[1] & 0x000fffff) | ((0x3ff + 23) << 20), U[0]);
    const tx = [0, 0, 0];
    for (let i = 0; i < 2; i++) {
      tx[i] = z | 0;
      z = (z - tx[i]) * X1P24;
    }
    tx[2] = z;
    let nx = 3;
    while (nx > 1 && tx[nx - 1] === 0.0) nx--;
    const n = remPio2Large(tx, nx, (ix >> 20) - (0x3ff + 23));
    if (sign !== 0) {
      Y0 = -Y0;
      Y1 = -Y1;
      return -n;
    }
    return n;
  }

  const IPIO2 = [
    0xa2f983, 0x6e4e44, 0x1529fc, 0x2757d1, 0xf534dd, 0xc0db62, 0x95993c, 0x439041, 0xfe5163,
    0xabdebb, 0xc561b7, 0x246e3a, 0x424dd2, 0xe00649, 0x2eea09, 0xd1921c, 0xfe1deb, 0x1cb129,
    0xa73ee8, 0x8235f5, 0x2ebb44, 0x84e99c, 0x7026b4, 0x5f7e41, 0x3991d6, 0x398353, 0x39f49c,
    0x845f8b, 0xbdf928, 0x3b1ff8, 0x97ffde, 0x05980f, 0xef2f11, 0x8b5a0a, 0x6d1f6d, 0x367ecf,
    0x27cb09, 0xb74f46, 0x3f669e, 0x5fea2d, 0x7527ba, 0xc7ebe5, 0xf17b3d, 0x0739f7, 0x8a5292,
    0xea6bfb, 0x5fb11f, 0x8d5d08, 0x560330, 0x46fc7b, 0x6babf0, 0xcfbc20, 0x9af436, 0x1da9e3,
    0x91615e, 0xe61b08, 0x659985, 0x5f14a0, 0x68408d, 0xffd880, 0x4d7327, 0x310606, 0x1556ca,
    0x73a8c9, 0x60e27b, 0xc08c6b,
  ];
  const PIO2 = [
    1.57079625129699707031e+00, 7.54978941586159635335e-08, 5.39030252995776476554e-15,
    3.28200341580791294123e-22, 1.27065575308067607349e-29, 1.22933308981111328932e-36,
    2.73370053816464559624e-44, 2.16741683877804819444e-51,
  ];

  /** Large arguments: x as `nx` 24-bit pieces of `tx` scaled by 2^e0; double precision. */
  function remPio2Large(x, nx, e0) {
    const f = new Float64Array(20), fq = new Float64Array(20), q = new Float64Array(20);
    const iq = new Int32Array(20);
    const jk = 4, jp = 4;
    const jx = nx - 1;
    let jv = ((e0 - 3) / 24) | 0;
    if (jv < 0) jv = 0;
    let q0 = e0 - 24 * (jv + 1);
    let j = jv - jx;
    const m = jx + jk;
    for (let i = 0; i <= m; i++, j++) f[i] = j < 0 ? 0 : IPIO2[j];
    for (let i = 0; i <= jk; i++) {
      let fw = 0;
      for (let k = 0; k <= jx; k++) fw += x[k] * f[jx + i - k];
      q[i] = fw;
    }
    let jz = jk, z, n, ih;
    for (;;) {
      // Distill q[] into iq[] reversingly.
      z = q[jz];
      for (let i = 0, k = jz; k > 0; i++, k--) {
        const fw = (X1P_24 * z) | 0;
        iq[i] = (z - X1P24 * fw) | 0;
        z = q[k - 1] + fw;
      }
      z = scalbn(z, q0);
      z -= 8.0 * Math.floor(z * 0.125);
      n = z | 0;
      z -= n;
      ih = 0;
      if (q0 > 0) {
        const i = iq[jz - 1] >> (24 - q0);
        n += i;
        iq[jz - 1] -= i << (24 - q0);
        ih = iq[jz - 1] >> (23 - q0);
      } else if (q0 === 0) {
        ih = iq[jz - 1] >> 23;
      } else if (z >= 0.5) {
        ih = 2;
      }
      if (ih > 0) { // q > 0.5
        n += 1;
        let carry = 0;
        for (let i = 0; i < jz; i++) { // 1 - q
          const k = iq[i];
          if (carry === 0) {
            if (k !== 0) {
              carry = 1;
              iq[i] = 0x1000000 - k;
            }
          } else {
            iq[i] = 0xffffff - k;
          }
        }
        if (q0 === 1) iq[jz - 1] &= 0x7fffff;
        else if (q0 === 2) iq[jz - 1] &= 0x3fffff;
        if (ih === 2) {
          z = 1.0 - z;
          if (carry !== 0) z -= scalbn(1.0, q0);
        }
      }
      if (z !== 0.0) break;
      let any = 0;
      for (let i = jz - 1; i >= jk; i--) any |= iq[i];
      if (any !== 0) break;
      // Recompute with more terms.
      let k = 1;
      while (iq[jk - k] === 0) k++;
      for (let i = jz + 1; i <= jz + k; i++) {
        f[jx + i] = IPIO2[jv + i];
        let fw = 0;
        for (let l = 0; l <= jx; l++) fw += x[l] * f[jx + i - l];
        q[i] = fw;
      }
      jz += k;
    }
    // Chop off zero terms.
    if (z === 0.0) {
      jz -= 1;
      q0 -= 24;
      while (iq[jz] === 0) {
        jz -= 1;
        q0 -= 24;
      }
    } else {
      z = scalbn(z, -q0);
      if (z >= X1P24) {
        const fw = (X1P_24 * z) | 0;
        iq[jz] = (z - X1P24 * fw) | 0;
        jz += 1;
        q0 += 24;
        iq[jz] = fw;
      } else {
        iq[jz] = z | 0;
      }
    }
    let fw = scalbn(1.0, q0);
    for (let i = jz; i >= 0; i--) {
      q[i] = fw * iq[i];
      fw *= X1P_24;
    }
    for (let i = jz; i >= 0; i--) {
      fw = 0;
      for (let k = 0; k <= jp && k <= jz - i; k++) fw += PIO2[k] * q[i + k];
      fq[jz - i] = fw;
    }
    fw = 0;
    for (let i = jz; i >= 0; i--) fw += fq[i];
    Y0 = ih === 0 ? fw : -fw;
    fw = fq[0] - fw;
    for (let i = 1; i <= jz; i++) fw += fq[i];
    Y1 = ih === 0 ? fw : -fw;
    return n & 7;
  }

  function sin(x) {
    x = +x;
    F[0] = x;
    const ix = U[1] & 0x7fffffff;
    if (ix <= 0x3fe921fb) { // |x| ~< pi/4
      if (ix < 0x3e500000) return x; // |x| < 2^-26
      return kSin(x, 0.0, 0);
    }
    if (ix >= 0x7ff00000) return x - x;
    const n = remPio2(x);
    switch (n & 3) {
      case 0: return kSin(Y0, Y1, 1);
      case 1: return kCos(Y0, Y1);
      case 2: return -kSin(Y0, Y1, 1);
      default: return -kCos(Y0, Y1);
    }
  }

  function cos(x) {
    x = +x;
    F[0] = x;
    const ix = U[1] & 0x7fffffff;
    if (ix <= 0x3fe921fb) {
      if (ix < 0x3e46a09e && (x | 0) === 0) return 1.0; // |x| < 2^-27 * sqrt(2)
      return kCos(x, 0.0);
    }
    if (ix >= 0x7ff00000) return x - x;
    const n = remPio2(x);
    switch (n & 3) {
      case 0: return kCos(Y0, Y1);
      case 1: return -kSin(Y0, Y1, 1);
      case 2: return -kCos(Y0, Y1);
      default: return kSin(Y0, Y1, 1);
    }
  }

  function tan(x) {
    x = +x;
    F[0] = x;
    const ix = U[1] & 0x7fffffff;
    if (ix <= 0x3fe921fb) {
      if (ix < 0x3e400000) return x; // |x| < 2^-27
      return kTan(x, 0.0, 0);
    }
    if (ix >= 0x7ff00000) return x - x;
    const n = remPio2(x);
    return kTan(Y0, Y1, n & 1);
  }

  // ---- asin, acos, atan, atan2 ----

  const PIO2_HI = 1.57079632679489655800e+00, PIO2_LO = 6.12323399573676603587e-17;
  const PS0 = 1.66666666666666657415e-01, PS1 = -3.25565818622400915405e-01;
  const PS2 = 2.01212532134862925881e-01, PS3 = -4.00555345006794114027e-02;
  const PS4 = 7.91534994289814532176e-04, PS5 = 3.47933107596021167570e-05;
  const QS1 = -2.40339491173441421878e+00, QS2 = 2.02094576023350569471e+00;
  const QS3 = -6.88283971605453293030e-01, QS4 = 7.70381505559019352791e-02;
  const X1P_120 = bits(0x38700000, 0);

  function rA(z) {
    const p = z * (PS0 + z * (PS1 + z * (PS2 + z * (PS3 + z * (PS4 + z * PS5)))));
    const q = 1.0 + z * (QS1 + z * (QS2 + z * (QS3 + z * QS4)));
    return p / q;
  }

  function asin(x) {
    x = +x;
    F[0] = x;
    const hx = U[1], lx = U[0];
    const ix = hx & 0x7fffffff;
    if (ix >= 0x3ff00000) { // |x| >= 1 or NaN
      if (((ix - 0x3ff00000) | lx) === 0) return x * PIO2_HI + X1P_120;
      return 0.0 / (x - x);
    }
    if (ix < 0x3fe00000) { // |x| < 0.5
      if (ix >= 0x00100000 && ix < 0x3e500000) return x;
      return x + x * rA(x * x);
    }
    const z = (1.0 - Math.abs(x)) * 0.5;
    const s = sqrt(z);
    const r = rA(z);
    if (ix >= 0x3fef3333) { // |x| > 0.975
      x = PIO2_HI - (2.0 * (s + s * r) - PIO2_LO);
    } else {
      const f = withLow(s, 0);
      const c = (z - f * f) / (s + f);
      x = 0.5 * PIO2_HI - (2.0 * s * r - (PIO2_LO - 2.0 * c) - (0.5 * PIO2_HI - 2.0 * f));
    }
    return hx >>> 31 ? -x : x;
  }

  function acos(x) {
    x = +x;
    F[0] = x;
    const hx = U[1], lx = U[0];
    const ix = hx & 0x7fffffff;
    if (ix >= 0x3ff00000) {
      if (((ix - 0x3ff00000) | lx) === 0) {
        if (hx >>> 31) return 2.0 * PIO2_HI + X1P_120;
        return 0.0;
      }
      return 0.0 / (x - x);
    }
    if (ix < 0x3fe00000) {
      if (ix <= 0x3c600000) return PIO2_HI + X1P_120; // |x| < 2^-57
      return PIO2_HI - (x - (PIO2_LO - x * rA(x * x)));
    }
    if (hx >>> 31) { // x < -0.5
      const z = (1.0 + x) * 0.5;
      const s = sqrt(z);
      const w = rA(z) * s - PIO2_LO;
      return 2.0 * (PIO2_HI - (s + w));
    }
    const z = (1.0 - x) * 0.5;
    const s = sqrt(z);
    const df = withLow(s, 0);
    const c = (z - df * df) / (s + df);
    const w = rA(z) * s + c;
    return 2.0 * (df + w);
  }

  const ATANHI = [
    4.63647609000806093515e-01, 7.85398163397448278999e-01, 9.82793723247329054082e-01,
    1.57079632679489655800e+00,
  ];
  const ATANLO = [
    2.26987774529616870924e-17, 3.06161699786838301793e-17, 1.39033110312309984516e-17,
    6.12323399573676603587e-17,
  ];
  const AT = [
    3.33333333333329318027e-01, -1.99999999998764832476e-01, 1.42857142725034663711e-01,
    -1.11111104054623557880e-01, 9.09088713343650656196e-02, -7.69187620504482999495e-02,
    6.66107313738753120669e-02, -5.83357013379057348645e-02, 4.97687799461593236017e-02,
    -3.65315727442169155270e-02, 1.62858201153657823623e-02,
  ];
  const ATAN_TINY = bits(0, 0x03800000);

  function atan(x) {
    x = +x;
    F[0] = x;
    const sign = U[1] >>> 31;
    const ix = U[1] & 0x7fffffff;
    if (ix >= 0x44100000) { // |x| >= 2^66
      if (x !== x) return x;
      const z = ATANHI[3] + ATAN_TINY;
      return sign ? -z : z;
    }
    let id;
    if (ix < 0x3fdc0000) { // |x| < 0.4375
      if (ix < 0x3e400000) return x; // |x| < 2^-27
      id = -1;
    } else {
      x = Math.abs(x);
      if (ix < 0x3ff30000) { // |x| < 1.1875
        if (ix < 0x3fe60000) {
          x = (2.0 * x - 1.0) / (2.0 + x);
          id = 0;
        } else {
          x = (x - 1.0) / (x + 1.0);
          id = 1;
        }
      } else if (ix < 0x40038000) { // |x| < 2.4375
        x = (x - 1.5) / (1.0 + 1.5 * x);
        id = 2;
      } else {
        x = -1.0 / x;
        id = 3;
      }
    }
    const z = x * x, w = z * z;
    const s1 = z * (AT[0] + w * (AT[2] + w * (AT[4] + w * (AT[6] + w * (AT[8] + w * AT[10])))));
    const s2 = w * (AT[1] + w * (AT[3] + w * (AT[5] + w * (AT[7] + w * AT[9]))));
    if (id < 0) return x - x * (s1 + s2);
    const r = ATANHI[id] - (x * (s1 + s2) - ATANLO[id] - x);
    return sign ? -r : r;
  }

  const PI = 3.1415926535897931160e+00, PI_LO = 1.2246467991473531772e-16;

  function atan2(y, x) {
    y = +y;
    x = +x;
    if (x !== x || y !== y) return x + y;
    F[0] = x;
    let ix = U[1];
    const lx = U[0];
    F[0] = y;
    let iy = U[1];
    const ly = U[0];
    if ((((ix - 0x3ff00000) >>> 0) | lx) === 0) return atan(y); // x = 1
    const m = ((iy >>> 31) & 1) | ((ix >>> 30) & 2); // 2 * sign(x) + sign(y)
    ix &= 0x7fffffff;
    iy &= 0x7fffffff;
    if ((iy | ly) === 0) { // y = 0
      switch (m) {
        case 0: case 1: return y;
        case 2: return PI;
        default: return -PI;
      }
    }
    if ((ix | lx) === 0) return m & 1 ? -PI / 2.0 : PI / 2.0; // x = 0
    if (ix === 0x7ff00000) { // x is infinite
      if (iy === 0x7ff00000) {
        switch (m) {
          case 0: return PI / 4.0;
          case 1: return -PI / 4.0;
          case 2: return 3.0 * PI / 4.0;
          default: return -3.0 * PI / 4.0;
        }
      }
      switch (m) {
        case 0: return 0.0;
        case 1: return -0.0;
        case 2: return PI;
        default: return -PI;
      }
    }
    if (ix + (64 << 20) < iy || iy === 0x7ff00000) return m & 1 ? -PI / 2.0 : PI / 2.0;
    const z = (m & 2) !== 0 && iy + (64 << 20) < ix ? 0.0 : atan(Math.abs(y / x));
    switch (m) {
      case 0: return z;
      case 1: return -z;
      case 2: return PI - (z - PI_LO);
      default: return (z - PI_LO) - PI;
    }
  }

  // ---- exp, expm1 ----

  const LN2HI = 6.93147180369123816490e-01, LN2LO = 1.90821492927058770002e-10;
  const INVLN2 = 1.44269504088896338700e+00;
  const P1 = 1.66666666666666019037e-01, P2 = -2.77777777770155933842e-03;
  const P3 = 6.61375632143793436117e-05, P4 = -1.65339022054652515390e-06;
  const P5 = 4.13813679705723846039e-08;

  function exp(x) {
    x = +x;
    F[0] = x;
    const sign = U[1] >>> 31;
    const hx = U[1] & 0x7fffffff;
    if (hx >= 0x4086232b) { // |x| >= 708.39...
      if (x !== x) return x;
      if (x > 709.782712893383973096) return x * X1P1023;
      if (x < -745.13321910194110842) return 0.0;
    }
    let hi, lo, k;
    if (hx > 0x3fd62e42) { // |x| > 0.5 ln2
      if (hx >= 0x3ff0a2b2) k = (INVLN2 * x + (sign ? -0.5 : 0.5)) | 0; // |x| >= 1.5 ln2
      else k = 1 - sign - sign;
      hi = x - k * LN2HI;
      lo = k * LN2LO;
      x = hi - lo;
    } else if (hx > 0x3e300000) { // |x| > 2^-28
      k = 0;
      hi = x;
      lo = 0.0;
    } else {
      return 1.0 + x;
    }
    const xx = x * x;
    const c = x - xx * (P1 + xx * (P2 + xx * (P3 + xx * (P4 + xx * P5))));
    const y = 1.0 + (x * c / (2.0 - c) - lo + hi);
    return k === 0 ? y : scalbn(y, k);
  }

  const O_THRESHOLD = 7.09782712893383973096e+02;
  const Q1 = -3.33333333333331316428e-02, Q2 = 1.58730158725481460165e-03;
  const Q3 = -7.93650757867487942473e-05, Q4 = 4.00821782732936239552e-06;
  const Q5 = -2.01099218183624371326e-07;

  function expm1(x) {
    x = +x;
    F[0] = x;
    const hx = U[1] & 0x7fffffff;
    const sign = U[1] >>> 31;
    if (hx >= 0x4043687a) { // |x| >= 56 ln2
      if (x !== x) return x;
      if (sign) return -1.0;
      if (x > O_THRESHOLD) return x * X1P1023;
    }
    let c, k;
    if (hx > 0x3fd62e42) { // |x| > 0.5 ln2
      let hi, lo;
      if (hx < 0x3ff0a2b2) { // and |x| < 1.5 ln2
        if (sign === 0) {
          hi = x - LN2HI;
          lo = LN2LO;
          k = 1;
        } else {
          hi = x + LN2HI;
          lo = -LN2LO;
          k = -1;
        }
      } else {
        k = (INVLN2 * x + (sign ? -0.5 : 0.5)) | 0;
        hi = x - k * LN2HI;
        lo = k * LN2LO;
      }
      x = hi - lo;
      c = (hi - x) - lo;
    } else if (hx < 0x3c900000) { // |x| < 2^-54
      return x;
    } else {
      c = 0.0;
      k = 0;
    }
    const hfx = 0.5 * x;
    const hxs = x * hfx;
    const r1 = 1.0 + hxs * (Q1 + hxs * (Q2 + hxs * (Q3 + hxs * (Q4 + hxs * Q5))));
    const t = 3.0 - r1 * hfx;
    let e = hxs * ((r1 - t) / (6.0 - x * t));
    if (k === 0) return x - (x * e - hxs);
    e = x * (e - c) - c;
    e -= hxs;
    if (k === -1) return 0.5 * (x - e) - 0.5;
    if (k === 1) {
      if (x < -0.25) return -2.0 * (e - (x + 0.5));
      return 1.0 + 2.0 * (x - e);
    }
    const twopk = bits((0x3ff + k) << 20, 0);
    if (k < 0 || k > 56) {
      let y = x - e + 1.0;
      if (k === 1024) y = y * 2.0 * X1P1023;
      else y = y * twopk;
      return y - 1.0;
    }
    const uf = bits((0x3ff - k) << 20, 0);
    if (k < 20) return (x - e + (1.0 - uf)) * twopk;
    return (x - (e + uf) + 1.0) * twopk;
  }

  // ---- log, log1p, log2, log10 ----

  const LG1 = 6.666666666666735130e-01, LG2 = 3.999999999940941908e-01;
  const LG3 = 2.857142874366239149e-01, LG4 = 2.222219843214978396e-01;
  const LG5 = 1.818357216161805012e-01, LG6 = 1.531383769920937332e-01;
  const LG7 = 1.479819860511658591e-01;

  // `reduce` leaves x's exponent in `K` and its significand, in [sqrt(2)/2, sqrt(2)), minus 1
  // in the return value; the caller has dealt with 0, negatives, inf, NaN and 1.
  let K = 0;
  function reduce(x) {
    F[0] = x;
    let hx = U[1];
    K = 0;
    if (hx < 0x00100000) { // subnormal: scale up
      K = -54;
      F[0] = x * X1P54;
      hx = U[1];
    }
    hx += 0x3ff00000 - 0x3fe6a09e;
    K += (hx >>> 20) - 0x3ff;
    U[1] = (hx & 0x000fffff) + 0x3fe6a09e;
    return F[0] - 1.0;
  }

  /** NaN, ±inf, -inf for ±0 and NaN for negatives, 0 for 1, else undefined. */
  function logSpecial(x) {
    F[0] = x;
    const hx = U[1], lx = U[0];
    if (hx < 0x00100000 || hx >>> 31) {
      if (((hx & 0x7fffffff) | lx) === 0) return -1.0 / (x * x);
      if (hx >>> 31) return (x - x) / 0.0;
      return undefined;
    }
    if (hx >= 0x7ff00000) return x;
    if (hx === 0x3ff00000 && lx === 0) return 0.0;
    return undefined;
  }

  function log(x) {
    x = +x;
    const special = logSpecial(x);
    if (special !== undefined) return special;
    const f = reduce(x);
    const hfsq = 0.5 * f * f;
    const s = f / (2.0 + f);
    const z = s * s, w = z * z;
    const t1 = w * (LG2 + w * (LG4 + w * LG6));
    const t2 = z * (LG1 + w * (LG3 + w * (LG5 + w * LG7)));
    const r = t2 + t1;
    const dk = K;
    return s * (hfsq + r) + dk * LN2LO - hfsq + f + dk * LN2HI;
  }

  const IVLN2HI = 1.44269504072144627571e+00, IVLN2LO = 1.67517131648865118353e-10;

  function log2(x) {
    x = +x;
    const special = logSpecial(x);
    if (special !== undefined) return special;
    const f = reduce(x);
    const hfsq = 0.5 * f * f;
    const s = f / (2.0 + f);
    const z = s * s, w = z * z;
    const t1 = w * (LG2 + w * (LG4 + w * LG6));
    const t2 = z * (LG1 + w * (LG3 + w * (LG5 + w * LG7)));
    const r = t2 + t1;
    const hi = withLow(f - hfsq, 0);
    const lo = f - hi - hfsq + s * (hfsq + r);
    let valHi = hi * IVLN2HI;
    let valLo = (lo + hi) * IVLN2LO + lo * IVLN2HI;
    const y = K;
    const ww = y + valHi;
    valLo += (y - ww) + valHi;
    valHi = ww;
    return valLo + valHi;
  }

  const IVLN10HI = 4.34294481878168880939e-01, IVLN10LO = 2.50829467116452752298e-11;
  const LOG10_2HI = 3.01029995663611771306e-01, LOG10_2LO = 3.69423907715893078616e-13;

  function log10(x) {
    x = +x;
    const special = logSpecial(x);
    if (special !== undefined) return special;
    const f = reduce(x);
    const hfsq = 0.5 * f * f;
    const s = f / (2.0 + f);
    const z = s * s, w = z * z;
    const t1 = w * (LG2 + w * (LG4 + w * LG6));
    const t2 = z * (LG1 + w * (LG3 + w * (LG5 + w * LG7)));
    const r = t2 + t1;
    const hi = withLow(f - hfsq, 0);
    const lo = f - hi - hfsq + s * (hfsq + r);
    let valHi = hi * IVLN10HI;
    const dk = K;
    const y = dk * LOG10_2HI;
    let valLo = dk * LOG10_2LO + (lo + hi) * IVLN10LO + lo * IVLN10HI;
    const ww = y + valHi;
    valLo += (y - ww) + valHi;
    valHi = ww;
    return valLo + valHi;
  }

  function log1p(x) {
    x = +x;
    F[0] = x;
    const hx = U[1];
    let k = 1, c = 0.0, f = 0.0;
    if (hx < 0x3fda827a || hx >>> 31) { // 1 + x < sqrt(2)+
      if (hx >= 0xbff00000) { // x <= -1
        if (x === -1.0) return x / 0.0;
        return (x - x) / 0.0;
      }
      if (((hx << 1) >>> 0) < 0x79400000) return x; // |x| < 2^-53
      if (hx <= 0xbfd2bec4) { // sqrt(2)/2- <= 1 + x < sqrt(2)+
        k = 0;
        c = 0.0;
        f = x;
      }
    } else if (hx >= 0x7ff00000) {
      return x;
    }
    if (k > 0) {
      const u = 1.0 + x;
      F[0] = u;
      let hu = U[1];
      hu += 0x3ff00000 - 0x3fe6a09e;
      k = (hu >>> 20) - 0x3ff;
      // Correction term ~ log(1 + x) - log(u), avoiding underflow in c / u.
      if (k < 54) {
        c = k >= 2 ? 1.0 - (u - x) : x - (u - 1.0);
        c /= u;
      } else {
        c = 0.0;
      }
      F[0] = u;
      U[1] = (hu & 0x000fffff) + 0x3fe6a09e;
      f = F[0] - 1.0;
    }
    const hfsq = 0.5 * f * f;
    const s = f / (2.0 + f);
    const z = s * s, w = z * z;
    const t1 = w * (LG2 + w * (LG4 + w * LG6));
    const t2 = z * (LG1 + w * (LG3 + w * (LG5 + w * LG7)));
    const r = t2 + t1;
    const dk = k;
    return s * (hfsq + r) + (dk * LN2LO + c) - hfsq + f + dk * LN2HI;
  }

  // ---- pow ----

  const BP = [1.0, 1.5];
  const DP_H = [0.0, 5.84962487220764160156e-01];
  const DP_L = [0.0, 1.35003920212974897128e-08];
  const TWO53 = 9007199254740992.0;
  const HUGE = 1.0e300, TINY = 1.0e-300;
  const L1 = 5.99999999999994648725e-01, L2 = 4.28571428578550184252e-01;
  const L3 = 3.33333329818377432918e-01, L4 = 2.72728123808534006489e-01;
  const L5 = 2.30660745775561754067e-01, L6 = 2.06975017800338417784e-01;
  const LG2_ = 6.93147180559945286227e-01, LG2_H = 6.93147182464599609375e-01;
  const LG2_L = -1.90465429995776804525e-09;
  const OVT = 8.0085662595372944372e-17;
  const CP = 9.61796693925975554329e-01, CP_H = 9.61796700954437255859e-01;
  const CP_L = -7.02846165095275826516e-09;
  const IVLN2 = 1.44269504088896338700e+00, IVLN2_H = 1.44269502162933349609e+00;
  const IVLN2_L = 1.92596299112661746887e-08;

  function pow(x, y) {
    x = +x;
    y = +y;
    F[0] = x;
    const hx = I[1], lx = U[0];
    F[0] = y;
    const hy = I[1], ly = U[0];
    let ix = hx & 0x7fffffff;
    const iy = hy & 0x7fffffff;
    if ((iy | ly) === 0) return 1.0; // x ** 0 is 1, even for NaN
    // ECMA-262: a NaN exponent gives NaN, and so does ±1 to ±Infinity.
    if (iy > 0x7ff00000 || (iy === 0x7ff00000 && ly !== 0)) return NaN;
    if (iy === 0x7ff00000 && ix === 0x3ff00000 && lx === 0) return NaN;
    if (hx === 0x3ff00000 && lx === 0) return 1.0; // 1 ** y is 1
    if (ix > 0x7ff00000 || (ix === 0x7ff00000 && lx !== 0)) return x + y;
    // Whether y is an integer when x < 0: 0 no, 1 odd, 2 even.
    let yisint = 0;
    if (hx < 0) {
      if (iy >= 0x43400000) {
        yisint = 2;
      } else if (iy >= 0x3ff00000) {
        const k = (iy >> 20) - 0x3ff;
        if (k > 20) {
          const j = ly >>> (52 - k);
          if ((j << (52 - k)) === (ly | 0)) yisint = 2 - (j & 1);
        } else if (ly === 0) {
          const j = iy >> (20 - k);
          if ((j << (20 - k)) === iy) yisint = 2 - (j & 1);
        }
      }
    }
    if (ly === 0) {
      if (iy === 0x7ff00000) { // y is ±inf
        if (ix >= 0x3ff00000) return hy >= 0 ? y : 0.0; // (|x| > 1) ** ±inf
        return hy >= 0 ? 0.0 : -y; // (|x| < 1) ** ±inf
      }
      if (iy === 0x3ff00000) return hy >= 0 ? x : 1.0 / x; // y is ±1
      if (hy === 0x40000000) return x * x; // y is 2
      if (hy === 0x3fe00000 && hx >= 0) return sqrt(x); // y is 0.5, x >= +0
    }
    let ax = Math.abs(x);
    if (lx === 0 && (ix === 0x7ff00000 || ix === 0 || ix === 0x3ff00000)) { // ±0, ±inf, ±1
      let z = ax;
      if (hy < 0) z = 1.0 / z;
      if (hx < 0) {
        if (((ix - 0x3ff00000) | yisint) === 0) z = (z - z) / (z - z); // (-1) ** non-integer
        else if (yisint === 1) z = -z;
      }
      return z;
    }
    let s = 1.0; // the result's sign
    if (hx < 0) {
      if (yisint === 0) return (x - x) / (x - x); // (x < 0) ** non-integer
      if (yisint === 1) s = -1.0;
    }
    let t1, t2;
    if (iy > 0x41e00000) { // |y| > 2^31
      if (iy > 0x43f00000) { // |y| > 2^64: over- or underflows
        if (ix <= 0x3fefffff) return hy < 0 ? HUGE * HUGE : TINY * TINY;
        if (ix >= 0x3ff00000) return hy > 0 ? HUGE * HUGE : TINY * TINY;
      }
      if (ix < 0x3fefffff) return hy < 0 ? s * HUGE * HUGE : s * TINY * TINY;
      if (ix > 0x3ff00000) return hy > 0 ? s * HUGE * HUGE : s * TINY * TINY;
      // |1 - x| <= 2^-20: log(x) by x - x^2/2 + x^3/3 - x^4/4.
      const t = ax - 1.0;
      const w = (t * t) * (0.5 - t * (0.3333333333333333333333 - t * 0.25));
      const u = IVLN2_H * t;
      const v = t * IVLN2_L - w * IVLN2;
      t1 = withLow(u + v, 0);
      t2 = v - (t1 - u);
    } else {
      let n = 0;
      if (ix < 0x00100000) { // subnormal x
        ax *= TWO53;
        n -= 53;
        F[0] = ax;
        ix = I[1];
      }
      n += (ix >> 20) - 0x3ff;
      const j = ix & 0x000fffff;
      let k;
      ix = j | 0x3ff00000;
      if (j <= 0x3988e) {
        k = 0; // |x| < sqrt(3/2)
      } else if (j < 0xbb67a) {
        k = 1; // |x| < sqrt(3)
      } else {
        k = 0;
        n += 1;
        ix -= 0x00100000;
      }
      ax = withHigh(ax, ix);
      // ss = s_h + s_l = (x - 1) / (x + 1) or (x - 1.5) / (x + 1.5)
      let u = ax - BP[k];
      let v = 1.0 / (ax + BP[k]);
      const ss = u * v;
      const sH = withLow(ss, 0);
      let tH = bits((((ix >>> 1) | 0x20000000) + 0x00080000 + (k << 18)) >>> 0, 0);
      let tL = ax - (tH - BP[k]);
      const sL = v * ((u - sH * tH) - sH * tL);
      // log(ax)
      let s2 = ss * ss;
      let r = s2 * s2 * (L1 + s2 * (L2 + s2 * (L3 + s2 * (L4 + s2 * (L5 + s2 * L6)))));
      r += sL * (sH + ss);
      s2 = sH * sH;
      tH = withLow(3.0 + s2 + r, 0);
      tL = r - ((tH - 3.0) - s2);
      u = sH * tH;
      v = sL * tH + tL * ss;
      const pH = withLow(u + v, 0);
      const pL = v - (pH - u);
      const zH = CP_H * pH;
      const zL = CP_L * pH + pL * CP + DP_L[k];
      const t = n;
      t1 = withLow(((zH + zL) + DP_H[k]) + t, 0);
      t2 = zL - (((t1 - t) - DP_H[k]) - zH);
    }
    // (y1 + y2) * (t1 + t2)
    const y1 = withLow(y, 0);
    const pL = (y - y1) * t1 + y * t2;
    let pH = y1 * t1;
    let z = pL + pH;
    F[0] = z;
    let j = I[1];
    const i = I[0];
    if (j >= 0x40900000) { // z >= 1024
      if (((j - 0x40900000) | i) !== 0) return s * HUGE * HUGE;
      if (pL + OVT > z - pH) return s * HUGE * HUGE;
    } else if ((j & 0x7fffffff) >= 0x4090cc00) { // z <= -1075
      if ((((j >>> 0) - 0xc090cc00) | i) !== 0) return s * TINY * TINY;
      if (pL <= z - pH) return s * TINY * TINY;
    }
    // 2 ** (pH + pL)
    const ii = j & 0x7fffffff;
    let k = (ii >> 20) - 0x3ff;
    let n = 0;
    if (ii > 0x3fe00000) { // |z| > 0.5: n = [z + 0.5]
      n = j + (0x00100000 >> (k + 1));
      k = ((n & 0x7fffffff) >> 20) - 0x3ff;
      const t = bits((n & ~(0x000fffff >> k)) >>> 0, 0);
      n = ((n & 0x000fffff) | 0x00100000) >> (20 - k);
      if (j < 0) n = -n;
      pH -= t;
    }
    const t = withLow(pL + pH, 0);
    const u = t * LG2_H;
    const v = (pL - (t - pH)) * LG2_ + t * LG2_L;
    z = u + v;
    const w = v - (z - u);
    const tt = z * z;
    const tt1 = z - tt * (P1 + tt * (P2 + tt * (P3 + tt * (P4 + tt * P5))));
    const r = (z * tt1) / (tt1 - 2.0) - (w + z * w);
    z = 1.0 - (r - z);
    F[0] = z;
    j = I[1] + (n << 20);
    if ((j >> 20) <= 0) z = scalbn(z, n); // subnormal result
    else z = withHigh(z, j >>> 0);
    return s * z;
  }

  // ---- cbrt (correctly rounded) ----

  const SPLIT = 134217729.0; // 2^27 + 1

  /** fma(a, b, -p) for p = a * b rounded: the product's rounding error, exactly (Dekker). */
  function productError(a, b, p) {
    let c = SPLIT * a;
    const ah = c - (c - a), al = a - ah;
    c = SPLIT * b;
    const bh = c - (c - b), bl = b - bh;
    return ((ah * bh - p) + ah * bl + al * bh) + al * bl;
  }

  const ESCALE = [1.0, bits(0x3ff428a2, 0xf98d728b), bits(0x3ff965fe, 0xa53d6e3d)];
  const CB0 = bits(0x3fe1b0ba, 0xbccfef9c), CB1 = bits(0x3fe2c9a3, 0xe94d1da5);
  const CB2 = bits(0xbfc4dc30, 0xb1a1ddba), CB3 = bits(0x3f97a8d3, 0xe4ec9b07);
  const U0 = bits(0x3fd55555, 0x55555555), U1 = bits(0x3fcc71c7, 0x1c71c71c);
  const RSC = [1.0, -1.0, 0.5, -0.5, 0.25, -0.25];
  const X1P_53 = bits(0x3ca00000, 0), X1P_52 = bits(0x3cb00000, 0);
  const X1P_60 = bits(0x3c300000, 0), X1P_75 = bits(0x3b400000, 0);
  const X1P_98 = bits(0x39d00000, 0), X1P64 = bits(0x43f00000, 0);
  const HARD1 = bits(0x4009b782, 0x23aa307c), HARD1_ROOT = bits(0x3ff79d15, 0xd0e8d59c);
  const HARD2 = bits(0x401a202b, 0xfc89ddff), HARD2_ROOT = bits(0x3ffde87a, 0xa837820f);

  function cbrt(x) {
    x = +x;
    F[0] = x;
    const sign = U[1] >>> 31;
    let e = (U[1] >>> 20) & 0x7ff;
    let mhi = U[1] & 0x000fffff, mlo = U[0];
    if (((e + 1) & 0x7ff) < 2) {
      if (e === 0x7ff || ((U[1] & 0x7fffffff) | U[0]) === 0) return x + x; // inf, NaN, ±0
      // Subnormal: normalize the significand, keeping e as the exponent it would have.
      F[0] = Math.abs(x) * X1P64;
      e = ((U[1] >>> 20) & 0x7ff) - 64;
      mhi = U[1] & 0x000fffff;
      mlo = U[0];
    }
    e += 3072;
    const et = (e / 3) | 0, it = e % 3;
    // 2^(3k+it) <= x < 2^(3k+it+1)
    const zz = bits((((0x3ff + it) << 20) | mhi | (sign << 31)) >>> 0, mlo);
    // cbrt(zz) = cbrt(z) * isc, where isc is 1, 2^(1/3) or 2^(2/3) and 1 <= z < 2
    const isc = sign ? -ESCALE[it] : ESCALE[it];
    const z = bits(0x3ff00000 | mhi, mlo);
    const r = 1.0 / z;
    const rr = r * RSC[(it << 1) | sign];
    const z2 = z * z;
    const c0 = CB0 + z * CB1;
    const c2 = CB2 + z * CB3;
    let y = c0 + z2 * c2;
    let y2 = y * y;
    let h = y2 * (y * r) - 1.0;
    y -= (h * y) * (U0 - U1 * h);
    y *= isc;
    y2 = y * y;
    let y2l = productError(y, y, y2);
    let y3 = y2 * y;
    let y3l = productError(y, y2, y3) + y * y2l;
    h = ((y3 - zz) + y3l) * rr;
    let dy = h * (y * U0);
    let y1 = y - dy;
    dy = (y - y1) - dy;
    let ady = Math.abs(dy);
    let ady0 = Math.abs(ady - X1P_53);
    let ady1 = Math.abs(ady - (X1P_52 + X1P_53));
    if (ady0 < X1P_75 || ady1 < X1P_75) {
      y2 = y1 * y1;
      y2l = productError(y1, y1, y2);
      y3 = y2 * y1;
      y3l = productError(y1, y2, y3) + y1 * y2l;
      h = ((y3 - zz) + y3l) * rr;
      dy = h * (y1 * U0);
      y = y1 - dy;
      dy = (y1 - y) - dy;
      y1 = y;
      ady = Math.abs(dy);
      ady0 = Math.abs(ady - X1P_53);
      ady1 = Math.abs(ady - (X1P_52 + X1P_53));
      if (ady0 < X1P_98 || ady1 < X1P_98) {
        const azz = Math.abs(zz);
        if (azz === HARD1) y1 = zz < 0 ? -HARD1_ROOT : HARD1_ROOT;
        if (azz === HARD2) y1 = zz < 0 ? -HARD2_ROOT : HARD2_ROOT;
      }
    }
    F[0] = y1;
    let hi = (U[1] + ((et - 1365) << 20)) >>> 0;
    let lo = U[0];
    // Within 2^-34 of a value whose low 34 bits are 0: an exact or near-exact cube root.
    if ((hi & 3) === 0 && lo <= 1) {
      F[0] = y1;
      let lo4 = U[0] + (164 << 15);
      let hi4 = U[1] + (lo4 > 0xffffffff ? 1 : 0);
      lo4 = (lo4 >>> 0) & 0xffff0000;
      if (Math.abs((bits(hi4 >>> 0, lo4 >>> 0) - y1) - dy) < X1P_60 || Math.abs(zz) === 1.0) {
        lo += 1 << 15;
        if (lo > 0xffffffff) hi = (hi + 1) >>> 0;
        lo = (lo >>> 0) & 0xffff0000;
      }
    }
    return bits(hi, lo >>> 0);
  }

  // ---- hypot ----

  const X1P700 = bits(0x6bb00000, 0), X1P_700 = bits(0x14300000, 0);

  function hypot2(x, y) {
    F[0] = x;
    let xh = U[1] & 0x7fffffff, xl = U[0];
    F[0] = y;
    let yh = U[1] & 0x7fffffff, yl = U[0];
    if (xh < yh || (xh === yh && xl < yl)) { // arrange |x| >= |y|
      const th = xh, tl = xl;
      xh = yh;
      xl = yl;
      yh = th;
      yl = tl;
    }
    const ex = xh >>> 20, ey = yh >>> 20;
    x = bits(xh, xl);
    y = bits(yh, yl);
    if (ey === 0x7ff) return y; // hypot(inf, NaN) is inf
    if (ex === 0x7ff || (yh | yl) === 0) return x;
    if (ex - ey > 64) return x + y;
    let z = 1.0;
    if (ex > 0x3ff + 510) {
      z = X1P700;
      x *= X1P_700;
      y *= X1P_700;
    } else if (ey < 0x3ff - 450) {
      z = X1P_700;
      x *= X1P700;
      y *= X1P700;
    }
    let c = x * SPLIT;
    let h = x - c + c;
    let l = x - h;
    const hx = x * x;
    const lx = h * h - hx + 2.0 * h * l + l * l;
    c = y * SPLIT;
    h = y - c + c;
    l = y - h;
    const hy = y * y;
    const ly = h * h - hy + 2.0 * h * l + l * l;
    return z * sqrt(ly + lx + hy + hx);
  }

  /** As `Math.hypot`: two arguments as the Rust function, others folded pairwise. */
  function hypot(x, y) {
    if (arguments.length === 2) return hypot2(+x, +y);
    const a = Array.prototype.map.call(arguments, Number);
    if (a.some((v) => v === Infinity || v === -Infinity)) return Infinity;
    let r = 0;
    for (const v of a) r = hypot2(r, v);
    return r;
  }

  // ---- sinh, cosh, tanh, asinh, acosh, atanh ----

  const KLN2 = bits(0x40962066, 0x151add8b);
  const EXPO2_SCALE = bits((0x3ff + 1021) << 20, 0);

  /** exp(x) / 2 for x >= log(DBL_MAX). */
  function expo2(x) {
    return exp(x - KLN2) * EXPO2_SCALE * EXPO2_SCALE;
  }

  function sinh(x) {
    x = +x;
    F[0] = x;
    const h = U[1] >>> 31 ? -0.5 : 0.5;
    const w = U[1] & 0x7fffffff;
    const absx = Math.abs(x);
    if (w < 0x40862e42) { // |x| < log(DBL_MAX)
      const t = expm1(absx);
      if (w < 0x3ff00000) {
        if (w < 0x3ff00000 - (26 << 20)) return x;
        return h * (2.0 * t - t * t / (t + 1.0));
      }
      return h * (t + t / (t + 1.0));
    }
    return 2.0 * h * expo2(absx);
  }

  function cosh(x) {
    x = Math.abs(+x);
    F[0] = x;
    const w = U[1];
    if (w < 0x3fe62e42) { // |x| < log(2)
      if (w < 0x3ff00000 - (26 << 20)) return 1.0;
      const t = expm1(x);
      return 1.0 + t * t / (2.0 * (1.0 + t));
    }
    if (w < 0x40862e42) { // |x| < log(DBL_MAX)
      const t = exp(x);
      return 0.5 * (t + 1.0 / t);
    }
    return expo2(x);
  }

  function tanh(x) {
    x = +x;
    F[0] = x;
    const sign = U[1] >>> 31;
    const w = U[1] & 0x7fffffff;
    x = Math.abs(x);
    let t;
    if (w > 0x3fe193ea) { // |x| > log(3)/2 or NaN
      if (w > 0x40340000) {
        t = 1.0 - 0.0 / x; // |x| > 20 or NaN
      } else {
        t = expm1(2.0 * x);
        t = 1.0 - 2.0 / (t + 2.0);
      }
    } else if (w > 0x3fd058ae) { // |x| > log(5/3)/2
      t = expm1(2.0 * x);
      t = t / (t + 2.0);
    } else if (w >= 0x00100000) {
      t = expm1(-2.0 * x);
      t = -t / (t + 2.0);
    } else {
      t = x; // subnormal
    }
    return sign ? -t : t;
  }

  const LN2 = 0.693147180559945309417232121458176568;

  function asinh(x) {
    x = +x;
    F[0] = x;
    const e = (U[1] >>> 20) & 0x7ff;
    const sign = U[1] >>> 31;
    x = Math.abs(x);
    if (e >= 0x3ff + 26) x = log(x) + LN2; // |x| >= 2^26, inf or NaN
    else if (e >= 0x3ff + 1) x = log(2.0 * x + 1.0 / (sqrt(x * x + 1.0) + x)); // |x| >= 2
    else if (e >= 0x3ff - 26) x = log1p(x + x * x / (sqrt(x * x + 1.0) + 1.0));
    return sign ? -x : x;
  }

  function acosh(x) {
    x = +x;
    F[0] = x;
    const e = (U[1] >>> 20) & 0x7ff;
    if (e < 0x3ff + 1) return log1p(x - 1.0 + sqrt((x - 1.0) * (x - 1.0) + 2.0 * (x - 1.0)));
    if (e < 0x3ff + 26) return log(2.0 * x - 1.0 / (x + sqrt(x * x - 1.0)));
    return log(x) + LN2;
  }

  function atanh(x) {
    x = +x;
    F[0] = x;
    const e = (U[1] >>> 20) & 0x7ff;
    const sign = U[1] >>> 31;
    let y = Math.abs(x);
    if (e < 0x3ff - 1) {
      if (e >= 0x3ff - 32) y = 0.5 * log1p(2.0 * y + 2.0 * y * y / (1.0 - y)); // |x| < 0.5
    } else {
      y = 0.5 * log1p(2.0 * (y / (1.0 - y)));
    }
    return sign ? -y : y;
  }

  const math = Object.freeze({
    sin, cos, tan, asin, acos, atan, atan2, exp, expm1, log, log1p, log2, log10, pow, cbrt,
    hypot, sinh, cosh, tanh, asinh, acosh, atanh,
  });
  Object.defineProperty(globalThis, "__luna_math", { value: math, configurable: true });
})();
