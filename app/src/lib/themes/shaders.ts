// Shader für die Glas-Themes. Alles in CSS-Pixeln, Ursprung oben links.

export const VERT = `#version 300 es
in vec2 a;
out vec2 v;
void main() { v = a * .5 + .5; gl_Position = vec4(a, 0., 1.); }`;

const NOISE = `
float hash(vec2 p) { p = fract(p * vec2(123.34, 456.21)); p += dot(p, p + 45.32); return fract(p.x * p.y); }
float noise(vec2 p) {
  vec2 i = floor(p), f = fract(p);
  f = f * f * f * (f * (f * 6. - 15.) + 10.);
  return mix(mix(hash(i), hash(i + vec2(1, 0)), f.x), mix(hash(i + vec2(0, 1)), hash(i + vec2(1, 1)), f.x), f.y);
}
float fbm(vec2 p) {
  float s = 0., a = .5;
  for (int i = 0; i < 4; i++) { s += a * noise(p); p = mat2(1.6, 1.2, -1.2, 1.6) * p + 7.3; a *= .5; }
  return s;
}`;

/** Perlmutt: Eisblau, Flieder, Rosé, Champagner. Ohne Grün, sonst wirkt es wie Neon. */
const PEARL = `
vec3 pearl(float t) {
  t = fract(t) * 4.;
  vec3 a = vec3(.44, .82, 1.), b = vec3(.60, .52, 1.), c = vec3(1., .58, .80), d = vec3(1., .84, .64);
  float f = smoothstep(0., 1., fract(t));
  return t < 1. ? mix(a, b, f) : t < 2. ? mix(b, c, f) : t < 3. ? mix(c, d, f) : mix(d, a, f);
}`;

/** Weichzeichnen in einer Richtung, 13 Punkte über bilineare Abtastung */
export const BLUR = `#version 300 es
precision highp float;
in vec2 v; out vec4 o;
uniform sampler2D uTex; uniform vec2 uDir;
void main() {
  vec4 c = texture(uTex, v) * .1964825501511404;
  c += (texture(uTex, v + uDir * 1.411764705882353) + texture(uTex, v - uDir * 1.411764705882353)) * .2969069646728344;
  c += (texture(uTex, v + uDir * 3.2941176470588234) + texture(uTex, v - uDir * 3.2941176470588234)) * .09447039785044732;
  c += (texture(uTex, v + uDir * 5.176470588235294) + texture(uTex, v - uDir * 5.176470588235294)) * .010381362401148057;
  o = c;
}`;

const COMMON = `#version 300 es
precision highp float;
in vec2 v; out vec4 o;
uniform vec2 uRes, uWin, uMon, uMouse, uLight;
uniform float uTime, uEnergy, uDpr, uDay;
uniform sampler2D uW0, uB1, uB2;
${NOISE}`;

/** Nordlicht über einem Bergsee. Wird mit der Geschwindigkeit der Downloads heller und schneller. */
export const AURORA = `${COMMON}
vec3 curtain(vec2 p, float t) {
  vec3 col = vec3(0.);
  for (int i = 0; i < 3; i++) {
    float k = float(i);
    float x = p.x * (.85 + .33 * k) + k * 4.7;
    x += .22 * sin(p.y * 1.7 + t * .11 + k * 2.1);
    float bend = fbm(vec2(x * .8 - t * .045, t * .05 + k * 7.));
    float y0 = .30 + .17 * k + (bend - .5) * .95;
    float h = p.y - y0;
    float len = mix(.22, .72, noise(vec2(x * 1.9 - t * .1, k * 9.)));
    float ray = .25 + 1.15 * pow(noise(vec2(x * 11. + bend * 12., t * .22 + k)), 1.5);
    ray *= .68 + .5 * noise(vec2(x * 46. + bend * 34., t * .5));
    float body = smoothstep(-.05, .03, h) * exp(-max(h, 0.) / len * 2.3);
    float up = clamp(h / len, 0., 1.);
    vec3 low = mix(vec3(.10, 1., .60), vec3(.05, .85, .95), .5 + .5 * sin(x * 1.3 + k));
    vec3 high = mix(vec3(.42, .22, 1.), vec3(1., .20, .62), noise(vec2(x * .9, k * 3. + t * .04)));
    vec3 c = mix(low, high, smoothstep(.12, .95, up));
    col += c * body * ray * (.95 - .22 * k);
    col += low * exp(-abs(h) * 5.5) * .10;
  }
  return col;
}
float ridge(float x, float s, float a, float b) { return b + a * (fbm(vec2(x * s, s)) - .5) + a * .22 * noise(vec2(x * s * 5., 3.)); }
vec3 sky(vec2 p, float t) {
  vec3 c = mix(vec3(.018, .045, .085), vec3(.006, .010, .034), smoothstep(.0, 1., p.y));
  vec2 g = p * 95.; vec2 id = floor(g); float h = hash(id);
  if (h > .965) {
    vec2 f = fract(g) - .5 - (vec2(hash(id + 3.), hash(id + 9.)) - .5) * .6;
    c += smoothstep(.13, 0., length(f)) * (.35 + .65 * sin(t * (1. + 3. * h) + h * 90.) * .5 + .3) * vec3(.8, .9, 1.);
  }
  return c + curtain(p, t) * (.80 + .80 * uEnergy);
}
void main() {
  vec2 p = vec2((v.x - .5) * uRes.x / uRes.y + .5, v.y);
  float t = uTime * .8;
  float shore = .150;
  vec3 c;
  if (p.y > shore) {
    c = sky(p, t);
    float far = ridge(p.x, 2.1, .16, .235), near = ridge(p.x + 9., 3.4, .13, .172);
    float m1 = smoothstep(.0025, -.0025, p.y - far), m2 = smoothstep(.0025, -.0025, p.y - near);
    vec3 glow = curtain(vec2(p.x, .5), t) * .05;
    c = mix(c, vec3(.018, .034, .058) + glow + .05 * vec3(.2, .6, .6) * smoothstep(far - .1, far, p.y), m1);
    c = mix(c, vec3(.006, .012, .022), m2);
  } else {
    float d = (shore - p.y) / shore;
    vec2 r = vec2(p.x + (noise(vec2(p.x * 26., d * 34. - t * .7)) - .5) * .020 * (.3 + d), shore + (shore - p.y) * 2.6 + (noise(vec2(p.x * 9., d * 46. - t * 1.1)) - .5) * .05 * d);
    c = curtain(r, t) * (.80 + .80 * uEnergy) * .62 + vec3(.006, .014, .028);
    float near = ridge(p.x + 9., 3.4, .13, .172);
    c *= smoothstep(-.01, .02, r.y - near);
    c += vec3(.004, .010, .018);
  }
  c = c / (1. + .32 * c);
  if (uDay > .5) {
    // Heller Ton: derselbe See im Morgenlicht, das Nordlicht als zarter Farbschleier
    vec3 dawn = mix(vec3(1., .915, .845), vec3(.70, .855, .965), smoothstep(.12, .95, p.y));
    float far = ridge(p.x, 2.1, .16, .235), near = ridge(p.x + 9., 3.4, .13, .172);
    vec2 r = p.y > shore ? p : vec2(p.x + (noise(vec2(p.x * 9., p.y * 160. - t)) - .5) * .02, shore + (shore - p.y) * 2.6);
    vec3 veil = curtain(r, t) * (.55 + .5 * uEnergy); veil /= 1. + veil;
    vec3 day = p.y > shore ? dawn : mix(vec3(.70, .855, .965), vec3(1., .915, .845), smoothstep(shore + .3, shore, r.y)) * .97;
    float strong = max(veil.r, max(veil.g, veil.b));
    day *= mix(vec3(1.), veil / max(strong, .001) * .55 + .45, strong * .85);
    if (p.y > shore) {
      day = mix(day, mix(vec3(.60, .74, .85), dawn, .30), smoothstep(.0025, -.0025, p.y - far));
      day = mix(day, vec3(.40, .57, .69), smoothstep(.0025, -.0025, p.y - near) * .9);
    } else day = mix(day, vec3(.50, .66, .77), .55 * smoothstep(.02, -.01, r.y - near));
    c = day;
  }
  o = vec4(c, 1.);
}`;

/** Perlmutt: Seidenfalten, auf den Kämmen schimmert Licht in Perlfarben. Dunkel schwarz, hell weiß. */
export const PRISMA = `${COMMON}
${PEARL}
float fold(vec2 p, float t) {
  float w = fbm(p * .5 + vec2(t * .018, 1.7));
  float w2 = noise(p * .8 + vec2(5.2, -t * .02) + 1.6 * w);
  return .5 + .5 * sin(p.x * 1.5 - p.y * 2.9 + 6.2 * w2 + 2.4 * w + t * .06);
}
void main() {
  vec2 asp = vec2(uRes.x / uRes.y, 1.);
  vec2 p = (v - .5) * asp * 1.7, m = (uMouse / uRes - .5) * asp * vec2(1., -1.) * 1.7;
  float t = uTime, e = .012, h = fold(p, t);
  vec2 g = vec2(fold(p + vec2(e, 0.), t) - h, fold(p + vec2(0., e), t) - h) / e;
  vec3 n = normalize(vec3(-g * .62, 1.));
  vec3 L = normalize(vec3(uLight.x, -uLight.y, .8)), H = normalize(L + vec3(0., 0., 1.));
  float s = max(dot(n, H), 0.), slope = 1. - n.z;
  vec3 c = mix(vec3(.008, .009, .015), vec3(.040, .040, .062), h);
  vec3 film = pearl(h * .55 + slope * .9 + dot(p, vec2(.16, .10)) + uLight.x * .10 + t * .004);
  c += film * pow(s, 7.) * smoothstep(.01, .42, slope) * (.66 + .34 * uEnergy);
  c += mix(film, vec3(1.), .35) * pow(s, 60.) * .42 * smoothstep(.02, .25, slope);
  c += film * .055 * exp(-dot(p - m, p - m) * 2.4);
  c = c / (1. + .3 * c);
  if (uDay > .5) {
    // Auf Weiß färbt das Licht, statt zu leuchten
    float crest = pow(s, 5.) * smoothstep(.01, .40, slope);
    c = mix(vec3(.835, .830, .885), vec3(.992, .985, 1.), smoothstep(.05, .95, h * .72 + .28 * n.y + .14));
    c *= mix(vec3(1.), film, .62 * crest + .16 * h);
    c += .30 * pow(s, 60.) * smoothstep(.02, .25, slope);
  }
  o = vec4(c, 1.);
}`;

/** Ruhiger Verlauf aus der Palette, damit Glas auch ohne Bild etwas zum Brechen hat */
export const PLAIN = `${COMMON}
uniform vec4 uBase, uAccent;
void main() {
  vec2 p = vec2(v.x * uRes.x / uRes.y, v.y);
  float glow = exp(-dot(p - vec2(uRes.x / uRes.y * .86, 1.05), p - vec2(uRes.x / uRes.y * .86, 1.05)) * 1.6);
  float low = exp(-dot(p - vec2(.1, -.1), p - vec2(.1, -.1)) * 2.2);
  // Breite Lichtbahnen, sonst hat das Glas nichts zum Brechen
  float band = smoothstep(.0, 1., sin((p.x * .8 + p.y * 1.3) * 3.4 + .6 * sin(p.x * 2.1)) * .5 + .5);
  o = vec4(mix(uBase.rgb, uAccent.rgb, .26 * glow + .12 * low + .055 * band), 1.);
}`;

/** Regen auf der Scheibe: beschlagenes Glas, Tropfen wischen es frei und brechen das Bild dahinter */
export const RAIN = `${COMMON}
uniform sampler2D uDrops, uFog;
vec2 wall(vec2 q) { return (q + uWin) / uMon; }
void main() {
  vec2 q = vec2(v.x, 1. - v.y) * uRes;
  float fog = texture(uFog, v).r;
  vec3 far = texture(uB2, wall(q)).rgb, mid = texture(uB1, wall(q)).rgb;
  vec3 near = mix(texture(uW0, wall(q)).rgb, mid, .5);
  vec3 c = mix(near, mix(mid, far, .62) * .92 + vec3(.022, .028, .040), smoothstep(.05, .95, fog));
  float grain = noise(q * .9) * noise(q * .31 + 9.);
  c += fog * (grain - .25) * .022;
  // Heller Ton: weißer Nebel statt Nacht
  if (uDay > .5) c = mix(sqrt(c), vec3(.90, .93, .97), .42 + .28 * fog);
  vec4 d = texture(uDrops, v);
  if (d.a > .02) {
    vec2 n = (d.rg / d.a - .5) * 2.;
    float r = length(n);
    vec2 off = -n * (46. + 190. * d.b / d.a);
    vec3 s = texture(uW0, wall(q + off)).rgb;
    s = mix(s, texture(uB1, wall(q + off)).rgb, .22);
    s = s * 1.55 + far * .16;
    s *= mix(1.10, .34, smoothstep(.40, 1.04, r));
    s += pow(max(dot(normalize(vec3(n, .72)), normalize(vec3(-.45, -.62, .75))), 0.), 30.) * .95;
    s += smoothstep(.50, .92, r) * max(n.y, 0.) * (far * 1.3 + .05);
    if (uDay > .5) s = mix(sqrt(clamp(s, 0., 1.)), vec3(.96, .98, 1.), .30);
    c = mix(c, s, smoothstep(.25, .62, d.a));
  }
  o = vec4(c, 1.);
}`;

/** Tropfen als kleine Punkte mit gewölbter Oberfläche, gezeichnet in die Tropfen-Karte */
export const DROP_VERT = `#version 300 es
in vec2 a; in vec4 drop; in float stretch;
uniform vec2 uRes;
out vec2 v; out float size;
void main() {
  v = a; size = drop.w;
  vec2 q = drop.xy + a * drop.z * vec2(1., 1. + stretch);
  gl_Position = vec4(q.x / uRes.x * 2. - 1., 1. - q.y / uRes.y * 2., 0., 1.);
}`;
export const DROP_FRAG = `#version 300 es
precision highp float;
in vec2 v; in float size; out vec4 o;
uniform float uWipe;
void main() {
  // oben schmaler als unten
  vec2 p = v; p.x *= 1. + .34 * smoothstep(.2, -1., v.y);
  float r = length(p);
  if (r > 1.) discard;
  float a = smoothstep(1., .78, r);
  if (uWipe > 0.) { o = vec4(0., 0., 0., a * uWipe); return; }
  o = vec4((p * .5 + .5) * a, size * a, a);
}`;

/**
 * Setzt das Fenster zusammen: Grundfläche und Scheiben aus Glas über dem Hintergrund.
 * Jede Scheibe bricht das Bild an ihrer gewölbten Kante, mit leichtem Farbsaum und Glanz.
 */
export const GLASS = `${COMMON}
const int MAX = 12;
uniform int uN, uSpace, uOpen;
uniform vec4 uRect[MAX]; uniform vec2 uInfo[MAX];
uniform vec4 uTint[4], uOpt[4], uLit[4], uExtra[4];
uniform vec2 uLimit;

vec4 cubic(sampler2D s, vec2 uv) {
  vec2 sz = vec2(textureSize(s, 0)); vec2 p = uv * sz - .5; vec2 f = fract(p); p -= f;
  vec2 w0 = (1. - f) * (1. - f) * (1. - f) / 6., w3 = f * f * f / 6.;
  vec2 w1 = (4. - 6. * f * f + 3. * f * f * f) / 6., w2 = 1. - w0 - w1 - w3;
  vec2 g0 = w0 + w1, g1 = w2 + w3, h0 = (w1 / g0 - .5 + p) / sz, h1 = (w3 / g1 + 1.5 + p) / sz;
  return (texture(s, h0) * g0.x + texture(s, vec2(h1.x, h0.y)) * g1.x) * g0.y + (texture(s, vec2(h0.x, h1.y)) * g0.x + texture(s, h1) * g1.x) * g1.y;
}
vec3 back(vec2 q, float blur) {
  vec2 uv = uSpace == 0 ? (q + uWin) / uMon : vec2(q.x / uRes.x, 1. - q.y / uRes.y);
  vec3 a = texture(uB1, uv).rgb;
  if (blur < 1.) return mix(texture(uW0, uv).rgb, a, blur);
  return mix(a, cubic(uB2, uv).rgb, min(blur - 1., 1.));
}
float box(vec2 q, vec4 r, float rad, out vec2 n) {
  vec2 h = r.zw * .5, p = q - r.xy - h; rad = min(rad, min(h.x, h.y));
  vec2 d = abs(p) - h + rad, m = max(d, 0.); float l = length(m);
  n = (l > 0. ? m / l : (d.x > d.y ? vec2(1., 0.) : vec2(0., 1.))) * vec2(p.x < 0. ? -1. : 1., p.y < 0. ? -1. : 1.);
  return l + min(max(d.x, d.y), 0.) - rad;
}
${PEARL}
// Grund unter Schrift: nie heller (dunkler Ton) oder dunkler (heller Ton) als die Grenze, weich ab dem Knie.
// Dieselbe Rechnung steht als tame() in glass.ts, dort prüft ein Test alle Mischungen.
vec3 tame(vec3 c, vec3 to) {
  const vec3 W = vec3(.2126, .7152, .0722);
  vec3 a = pow(clamp(c, 0., 1.), vec3(2.2)), b = pow(to, vec3(2.2));
  float s = uLimit.y > 0. ? 1. : 0.;
  float d = abs(s - dot(a, W)), top = abs(s - uLimit.x), knee = top * .55;
  if (d <= knee) return c;
  float want = knee + (top - knee) * (1. - exp(-(d - knee) / (top - knee)));
  float t = clamp((want - d) / min(abs(s - dot(b, W)) - d, -1e-4), 0., 1.);
  return pow(mix(a, b, t), vec3(1. / 2.2));
}
/** Licht auf der Scheibe, getrennt von ihrer Fläche: Vor dem Glas von Windows malen wir nur das Licht */
vec4 glass(vec2 q, vec4 r, float d, vec2 n, int k) {
  vec4 opt = uOpt[k], lit = uLit[k], ex = uExtra[k];
  float bevel = opt.z, t = clamp(-d / bevel, 0., 1.), p = pow(1. - t, 2.6);
  // Wölbung: am Rand zeigt das Glas, was weiter innen liegt
  vec2 off = -n * opt.w * p;
  float blur = opt.x * (1. - .55 * p);
  vec4 tint = uTint[k];
  vec3 c = uOpen == 1 ? tint.rgb : back(q + off, blur);
  if (lit.x > 0. && uOpen == 0) c = vec3(back(q + off * (1. - lit.x), blur).r, c.g, back(q + off * (1. + lit.x), blur).b);
  float l = dot(c, vec3(.2126, .7152, .0722));
  if (uOpen == 0) c = max(mix(vec3(l), c, opt.y), 0.);
  c = mix(c, tint.rgb, tint.a * (1. - .30 * p));
  // Glanzkante folgt dem Licht, gegenüber ein schwächerer Widerschein
  float a = dot(n, uLight);
  float rim = smoothstep(1.35, .25, abs(d + .75));
  float spec = pow(max(a, 0.), 1.6) + .55 * pow(max(-a, 0.), 2.4) + .09;
  vec3 hue = mix(vec3(1.), pearl(atan(n.y, n.x) * .16 + dot(q, vec2(.0011, .0007)) + uLight.x * .2), ex.x);
  c = min(c, 1.);
  vec3 shine = hue * lit.y * rim * spec;
  vec3 glow = hue * lit.y * .20 * exp(d / (bevel * .30)) * (pow(max(a, 0.), 1.4) + .5 * pow(max(-a, 0.), 2.));
  // Dunkler Saum innen gibt dem Glas Dicke
  c *= 1. - ex.y * exp(-abs(d + bevel * .42) / (bevel * .22)) * .5;
  if (lit.z > 0.) {
    float y = (q.y - r.y) / max(ex.z, 1.);
    glow += lit.z * (y < .5 ? mix(.46, .20, y * 2.) : .04 * max(0., 1. - y)) * step(0., y) * smoothstep(1., .92, y);
  }
  if (uOpen == 1) {
    float a = tint.a * (1. - .30 * p), m = clamp(max(glow.r + shine.r, max(glow.g + shine.g, glow.b + shine.b)), 0., 1.);
    a = a + (1. - a) * m;
    return vec4(tame(c + glow, tint.rgb) + shine, a);
  }
  return vec4(tame(c + glow, tint.rgb) + shine, 1.);
}
void main() {
  vec2 q = vec2(v.x, 1. - v.y) * uRes, n;
  float aa = .6 / uDpr;
  float d = box(q, uRect[0], uInfo[0].x, n);
  float alpha = smoothstep(aa, -aa, d);
  if (alpha <= 0.) { o = vec4(0.); return; }
  // „offen“: Zwischen den Scheiben bleibt das Fensterglas von Windows sichtbar. Alles vormultipliziert.
  vec4 c = uOpen == 1 ? vec4(0.) : glass(q, uRect[0], d, n, 0);
  for (int i = 1; i < uN; i++) {
    int k = int(uInfo[i].y); vec4 r = uRect[i]; float rad = uInfo[i].x;
    float ds = box(q - vec2(0., uLit[k].w * 10.), r, rad, n);
    float dp = box(q, r, rad, n);
    if (dp > 0.) {
      float dark = .34 * uLit[k].w * exp(-max(ds, 0.) / (6. + 20. * uLit[k].w));
      c = vec4(c.rgb * (1. - dark), c.a + (1. - c.a) * dark);
    }
    if (dp < aa) { vec4 g = glass(q, r, dp, n, k); c = mix(c, vec4(g.rgb * g.a, g.a), smoothstep(aa, -aa, dp)); }
  }
  c.rgb += (hash(q + fract(uTime)) - .5) / 200. * c.a;
  c = clamp(c, 0., 1.);
  o = vec4(min(c.rgb, c.a), c.a) * alpha;
}`;
