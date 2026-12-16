.pragma library

// Colour arithmetic for Theme: a Material 3 scheme from one or two colours, and the seats' colours.
// Tones are CIELAB lightness (as M3's HCT tone), hue and chroma CIELCh(ab): close to M3's own
// tonal palettes, without the whole of CAM16.

function parse(hex) {
    let h = String(hex).replace(/^#/, "");
    if (h.length === 8) // AARRGGBB (Qt) or RRGGBBAA: the caller says which; here RRGGBB is enough
        h = h.slice(2);
    const n = parseInt(h, 16);
    return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
}

function hex(rgb) {
    return "#" + rgb.map(v => Math.max(0, Math.min(255, Math.round(v))).toString(16).padStart(2, "0")).join("");
}

function lin(c) {
    c /= 255;
    return c <= 0.04045 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4);
}

function gam(x) {
    return 255 * (x <= 0.0031308 ? 12.92 * x : 1.055 * Math.pow(x, 1 / 2.4) - 0.055);
}

// ---- CIELAB (D65) ----
const WX = 0.95047, WZ = 1.08883;

function labF(t) {
    return t > 216 / 24389 ? Math.cbrt(t) : (24389 / 27 * t + 16) / 116;
}

function labFi(t) {
    const t3 = t * t * t;
    return t3 > 216 / 24389 ? t3 : (116 * t - 16) / (24389 / 27);
}

function toLch(h) {
    const [r, g, b] = parse(h).map(lin);
    const x = (0.4124564 * r + 0.3575761 * g + 0.1804375 * b) / WX;
    const y = 0.2126729 * r + 0.7151522 * g + 0.0721750 * b;
    const z = (0.0193339 * r + 0.1191920 * g + 0.9503041 * b) / WZ;
    const fx = labF(x), fy = labF(y), fz = labF(z);
    const L = 116 * fy - 16, A = 500 * (fx - fy), B = 200 * (fy - fz);
    return { L: L, C: Math.hypot(A, B), h: (Math.atan2(B, A) * 180 / Math.PI + 360) % 360 };
}

// linear sRGB of an LCh colour, or null outside the gamut
function lchRgb(L, C, h) {
    const A = C * Math.cos(h * Math.PI / 180), B = C * Math.sin(h * Math.PI / 180);
    const fy = (L + 16) / 116, fx = fy + A / 500, fz = fy - B / 200;
    const x = labFi(fx) * WX, y = L > 8 ? fy * fy * fy : L / (24389 / 27), z = labFi(fz) * WZ;
    const r = 3.2404542 * x - 1.5371385 * y - 0.4985314 * z;
    const g = -0.9692660 * x + 1.8760108 * y + 0.0415560 * z;
    const b = 0.0556434 * x - 0.2040259 * y + 1.0572252 * z;
    const e = 1e-4;
    if (r < -e || g < -e || b < -e || r > 1 + e || g > 1 + e || b > 1 + e)
        return null;
    return [r, g, b];
}

// the colour of that tone and hue, with as much of the chroma as sRGB holds
function tone(h, C, L) {
    if (L <= 0)
        return "#000000";
    if (L >= 100)
        return "#ffffff";
    let lo = 0, hi = C, best = lchRgb(L, 0, h);
    if (lchRgb(L, C, h))
        best = lchRgb(L, C, h);
    else
        for (let i = 0; i < 18; i++) {
            const mid = (lo + hi) / 2, c = lchRgb(L, mid, h);
            if (c) {
                best = c;
                lo = mid;
            } else {
                hi = mid;
            }
        }
    return hex(best.map(gam));
}

// ---- the scheme ----
// tones of each role: [dark, light]
const ROLES = {
    p: ["p", 80, 40], onp: ["p", 20, 100], pc: ["p", 30, 90], onpc: ["p", 90, 10],
    s: ["s", 80, 40], sc: ["s", 30, 90], onsc: ["s", 90, 10],
    ter: ["t", 80, 40], terc: ["t", 30, 90], ontc: ["t", 90, 10],
    err: ["e", 80, 40], errc: ["e", 30, 90], onerrc: ["e", 90, 10],
    ok: ["g", 80, 40], okc: ["g", 30, 90], onokc: ["g", 90, 10],
    warn: ["w", 80, 45], warnc: ["w", 30, 90], onwarnc: ["w", 90, 10],
    bg: ["n", 6, 98], c0: ["n", 10, 96], c1: ["n", 12, 94], c2: ["n", 17, 92], c3: ["n", 22, 90], bright: ["n", 24, 98],
    on: ["n", 90, 10], onv: ["v", 80, 30], ol: ["v", 60, 50], olv: ["v", 30, 80],
};

// A whole scheme from a colour (and a second one for the tertiary hue, if the source has it).
function scheme(seed, dark, second) {
    const p = toLch(seed);
    const t2 = second ? toLch(second) : null;
    const pal = {
        p: [p.h, Math.max(36, Math.min(p.C, 60))],
        s: [p.h, 16],
        t: t2 && t2.C > 12 ? [t2.h, Math.max(24, Math.min(t2.C, 50))] : [(p.h + 60) % 360, 24],
        e: [25, 70],
        g: [145, 30],
        w: [80, 42],
        n: [p.h, 5],
        v: [p.h, 8],
    };
    const out = { dark: dark };
    for (const k in ROLES) {
        const [w, d, l] = ROLES[k];
        out[k] = tone(pal[w][0], pal[w][1], dark ? d : l);
    }
    return out;
}

// The roles that a source lacks, filled in from its primary (e.g. Caelestia has no warning colours).
function fill(roles, dark) {
    const all = scheme(roles.p || "#86cbff", dark);
    const out = { dark: dark };
    for (const k in ROLES)
        out[k] = roles[k] || all[k];
    return out;
}

// ---- OKLab, for the seats ----
function oklch(h) {
    const [r, g, b] = parse(h).map(lin);
    const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
    const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
    const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
    const L = 0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s;
    const A = 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s;
    const B = 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s;
    return { L: L, C: Math.hypot(A, B), h: (Math.atan2(B, A) * 180 / Math.PI + 360) % 360 };
}

function fromOklch(L, C, h) {
    const a = C * Math.cos(h * Math.PI / 180), b = C * Math.sin(h * Math.PI / 180);
    const l = Math.pow(L + 0.3963377774 * a + 0.2158037573 * b, 3);
    const m = Math.pow(L - 0.1055613458 * a - 0.0638541728 * b, 3);
    const s = Math.pow(L - 0.0894841775 * a - 1.291485548 * b, 3);
    const rgb = [4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s, -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s, -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s];
    return hex(rgb.map(x => gam(Math.max(0, Math.min(1, x)))));
}

// Sixteen seat colours: the same lightness and chroma, the hue turned by the golden angle from the
// primary's (or `hue`, the main desktop's, so that every screen has the same ones). Seat 1 (the
// computer's own desktop) is that hue itself.
function seats(primary, dark, hue) {
    const h0 = hue === undefined || hue === null ? oklch(primary).h : hue;
    const out = [];
    for (let i = 0; i < 16; i++)
        out.push(fromOklch(dark ? 0.82 : 0.5, dark ? 0.1 : 0.13, (h0 + i * 137.508) % 360));
    return out;
}

// how light a colour looks, 0..1
function lightness(h) {
    return toLch(h).L / 100;
}
