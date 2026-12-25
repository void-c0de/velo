// Zeichnet das Glas hinter der Oberfläche. Liest das Hintergrundbild, bricht es an den Scheiben und
// zeigt je nach Theme eine bewegte Szene. Zeichnet nur, wenn sich etwas geändert hat.

import { Drops } from "./drops";
import type { LookSettings } from "./blocks";
import type { Glass, Look } from "./glass";
import { AURORA, BLUR, DROP_FRAG, DROP_VERT, GLASS, PLAIN, PRISMA, RAIN, VERT } from "./shaders";

export interface Pane {
  x: number;
  y: number;
  w: number;
  h: number;
  r: number;
  kind: number;
}

interface Target {
  tex: WebGLTexture;
  fbo: WebGLFramebuffer;
  w: number;
  h: number;
}

type Uniform = number | number[] | Float32Array;
interface Prog {
  p: WebGLProgram;
  at: Map<string, WebGLUniformLocation | null>;
}

const MAX_PANES = 11;

/** Bilder pro Sekunde (0: gar keine) und Tempo der Szene (0: steht) */
export function pace(motion: LookSettings["motion"], now: { focused: boolean; hidden: boolean; reduced: boolean }): { fps: number; speed: number } {
  const still = motion === "still" || now.reduced;
  const top = motion === "calm" ? 30 : 60;
  return { fps: now.hidden ? 0 : now.focused ? top : Math.min(top, 20), speed: still ? 0 : motion === "calm" ? 0.5 : 1 };
}

export class Stage {
  #gl: WebGL2RenderingContext;
  #progs = new Map<string, Prog>();
  #targets = new Map<string, Target>();
  #quad: WebGLVertexArrayObject;
  #dropVao: WebGLVertexArrayObject;
  #dropBuf: WebGLBuffer;
  #dropData = new Float32Array(900 * 5);
  #float: boolean;
  #wall: WebGLTexture;
  #look: Look | null = null;
  #drops = new Drops(1, 1);
  #last = 0;
  #time = 40;
  #dirty = true;

  /** Fenster in CSS-Pixeln und seine Lage auf dem Bildschirm */
  w = 1;
  h = 1;
  dpr = 1;
  x = 0;
  y = 0;
  mon = { w: 1, h: 1 };
  panes: Pane[] = [];
  mouse = { x: 300, y: 0 };
  #light = { x: -0.5, y: -0.86 };
  /** 0 bis 1, wie schnell gerade geladen wird */
  energy = 0;
  #energy = 0;
  /** Tempo der Szene, 0 = Standbild: Dann zeichnet die Leinwand nur bei Änderungen */
  speed = 1;
  /** Wird gerufen, sobald es etwas Neues zu zeichnen gibt */
  wake = () => {};

  constructor(readonly canvas: HTMLCanvasElement) {
    const gl = canvas.getContext("webgl2", { alpha: true, premultipliedAlpha: true, antialias: false, depth: false, powerPreference: "low-power" });
    if (!gl) throw new Error("WebGL2 fehlt");
    this.#gl = gl;
    this.#float = !!gl.getExtension("EXT_color_buffer_float");
    this.#quad = gl.createVertexArray();
    gl.bindVertexArray(this.#quad);
    const buf = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, buf);
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), gl.STATIC_DRAW);
    gl.enableVertexAttribArray(0);
    gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
    this.#dropVao = gl.createVertexArray();
    gl.bindVertexArray(this.#dropVao);
    gl.enableVertexAttribArray(0);
    gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
    this.#dropBuf = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, this.#dropBuf);
    gl.bufferData(gl.ARRAY_BUFFER, this.#dropData.byteLength, gl.DYNAMIC_DRAW);
    gl.enableVertexAttribArray(1);
    gl.vertexAttribPointer(1, 4, gl.FLOAT, false, 20, 0);
    gl.vertexAttribDivisor(1, 1);
    gl.enableVertexAttribArray(2);
    gl.vertexAttribPointer(2, 1, gl.FLOAT, false, 20, 16);
    gl.vertexAttribDivisor(2, 1);
    this.#wall = this.#texture();
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 1, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array([30, 36, 52, 255]));
  }

  /** Der Grafiktreiber hat die Leinwand weggenommen (Neustart des Treibers, Ruhezustand) */
  get lost() {
    return this.#gl.isContextLost();
  }

  set look(look: Look) {
    this.#look = look;
    this.touch();
  }

  /** Bewegt sich die Szene von selbst? */
  get alive() {
    return this.speed > 0 && !!this.#look && this.#look.scene !== "wall" && this.#look.scene !== "plain";
  }

  touch() {
    this.#dirty = true;
    this.wake();
  }

  size(w: number, h: number, dpr: number) {
    if (w === this.w && h === this.h && dpr === this.dpr) return;
    this.w = w;
    this.h = h;
    this.dpr = dpr;
    this.canvas.width = Math.max(1, Math.round(w * dpr));
    this.canvas.height = Math.max(1, Math.round(h * dpr));
    this.#drops.resize(w, h);
    this.#dirty = true;
  }

  /** Hintergrundbild, schon auf das Seitenverhältnis des Bildschirms zugeschnitten */
  wallpaper(image: TexImageSource, mon: { w: number; h: number }) {
    const gl = this.#gl;
    this.mon = mon;
    gl.bindTexture(gl.TEXTURE_2D, this.#wall);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, image);
    gl.generateMipmap(gl.TEXTURE_2D);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR_MIPMAP_LINEAR);
    const k = Math.min(1, 1440 / mon.h);
    this.#blur(this.#wall, "w", Math.round((mon.w * k) / 4), Math.round((mon.h * k) / 4));
    this.touch();
  }

  /** Zeichnet ein Bild. Gibt zurück, ob gleich noch eins nötig ist. */
  frame(now: number): boolean {
    const look = this.#look;
    if (!look) return false;
    const dt = Math.min(0.1, Math.max(0, (now - this.#last) / 1000));
    this.#last = now;
    const moving = this.#glide(dt);
    if (!this.#dirty && !this.alive && !moving) return false;
    this.#dirty = false;
    const step = dt * this.speed;
    this.#time += step * (1 + 1.7 * this.#energy);
    const gl = this.#gl;
    gl.disable(gl.BLEND);
    let set = { sharp: this.#wall, mid: this.#targets.get("w1")?.tex ?? this.#wall, soft: this.#targets.get("w2")?.tex ?? this.#wall };
    if (look.scene !== "wall") {
      const k = look.scene === "rain" ? this.dpr : 0.6 * this.dpr;
      const scene = this.#target("scene", Math.round(this.w * k), Math.round(this.h * k));
      if (look.scene === "rain") this.#rain(step);
      this.#use(look.scene, { aurora: AURORA, prisma: PRISMA, rain: RAIN, plain: PLAIN }[look.scene], scene, {
        ...this.#shared(),
        ...this.#textures(set),
        ...(look.scene === "plain" ? { uBase: [...look.base, 1], uAccent: [...look.accent, 1] } : {}),
        ...(look.scene === "rain" ? { uDrops: this.#bind(3, this.#targets.get("drops")!.tex), uFog: this.#bind(4, this.#targets.get("fog")!.tex) } : {}),
      }, ["uW0", "uB1", "uB2", "uDrops", "uFog"]);
      // Verkleinerte Fassungen, sonst wird beim Weichzeichnen aus jedem kleinen Tropfen ein Punktgitter
      gl.activeTexture(gl.TEXTURE7);
      gl.bindTexture(gl.TEXTURE_2D, scene.tex);
      gl.generateMipmap(gl.TEXTURE_2D);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR_MIPMAP_LINEAR);
      this.#blur(scene.tex, "s", Math.round(this.w / 4), Math.round(this.h / 4));
      set = { sharp: scene.tex, mid: this.#targets.get("s1")!.tex, soft: this.#targets.get("s2")!.tex };
    }
    const glasses = [look.window, ...look.kinds];
    while (glasses.length < 4) glasses.push(look.window);
    const pick = (f: (g: Glass) => number[]) => glasses.flatMap(f);
    const panes = [{ x: 0, y: 0, w: this.w, h: this.h, r: look.radius, kind: 0 }, ...this.panes.slice(0, MAX_PANES)];
    this.#use("glass", GLASS, null, {
      ...this.#shared(),
      ...this.#textures(set),
      uN: panes.length,
      uLimit: [look.limit, look.light ? 1 : -1],
      uSpace: look.scene === "wall" ? 0 : 1,
      uOpen: look.open ? 1 : 0,
      "uRect[0]": panes.flatMap((p) => [p.x, p.y, p.w, p.h]),
      "uInfo[0]": panes.flatMap((p) => [p.r, p.kind]),
      "uTint[0]": pick((g) => g.tint),
      "uOpt[0]": pick((g) => [g.blur, g.sat, g.bevel, g.bend]),
      "uLit[0]": pick((g) => [g.fringe ?? 0, g.rim, g.gloss ?? 0, g.shadow ?? 0]),
      "uExtra[0]": pick((g) => [g.hue ?? 0, g.depth ?? 0, g.glossHeight ?? 40, 0]),
    }, ["uW0", "uB1", "uB2", "uN", "uSpace", "uOpen"]);
    return this.alive || moving;
  }

  free() {
    this.#gl.getExtension("WEBGL_lose_context")?.loseContext();
  }

  /** Licht und Energie laufen ihrem Ziel weich hinterher */
  #glide(dt: number): boolean {
    if (!this.speed) return false;
    const dx = this.mouse.x - this.w / 2;
    const dy = this.mouse.y - this.h * 0.62;
    const l = Math.hypot(dx, dy) || 1;
    const k = 1 - Math.exp(-dt * 7);
    const ex = dx / l - this.#light.x;
    const ey = dy / l - this.#light.y;
    this.#light.x += ex * k;
    this.#light.y += ey * k;
    this.#energy += (this.energy - this.#energy) * (1 - Math.exp(-dt * 0.9));
    return Math.abs(ex) + Math.abs(ey) > 0.004;
  }

  #shared(): Record<string, Uniform> {
    const l = Math.hypot(this.#light.x, this.#light.y) || 1;
    return {
      uRes: [this.w, this.h],
      uWin: [this.x, this.y],
      uMon: [this.mon.w, this.mon.h],
      uMouse: [this.mouse.x, this.mouse.y],
      uLight: [this.#light.x / l, this.#light.y / l],
      uTime: this.#time,
      uEnergy: this.#energy,
      uDpr: this.dpr,
      uDay: this.#look?.light ? 1 : 0,
    };
  }

  #textures(s: { sharp: WebGLTexture; mid: WebGLTexture; soft: WebGLTexture }): Record<string, Uniform> {
    return { uW0: this.#bind(0, s.sharp), uB1: this.#bind(1, s.mid), uB2: this.#bind(2, s.soft) };
  }

  #bind(unit: number, tex: WebGLTexture): number {
    const gl = this.#gl;
    gl.activeTexture(gl.TEXTURE0 + unit);
    gl.bindTexture(gl.TEXTURE_2D, tex);
    gl.activeTexture(gl.TEXTURE7);
    return unit;
  }

  #rain(dt: number) {
    const gl = this.#gl;
    const d = this.#drops;
    if (d.w !== this.w || d.h !== this.h) d.resize(this.w, this.h);
    // Beim ersten Mal ist die Scheibe schon nass
    if (!d.list.length) for (let i = 0; i < 260; i++) d.step(0.05, 0.6);
    // Kleine Schritte, sonst springen die Tropfen bei wenigen Bildern
    for (let left = dt; left > 0; left -= 0.05) d.step(Math.min(left, 0.05), this.#energy);
    let n = 0;
    for (const o of d.list) this.#dropData.set([o.x, o.y, o.r * 1.12, Math.min(1, o.r / 20), Math.min(0.55, o.v / 420)], n++ * 5);
    gl.bindBuffer(gl.ARRAY_BUFFER, this.#dropBuf);
    gl.bufferSubData(gl.ARRAY_BUFFER, 0, this.#dropData, 0, n * 5);
    const fresh = !this.#targets.has("fog");
    const fog = this.#target("fog", Math.round(this.w / 2), Math.round(this.h / 2), this.#float);
    const drops = this.#target("drops", Math.round(this.w * this.dpr), Math.round(this.h * this.dpr));
    gl.enable(gl.BLEND);
    // Die Scheibe beschlägt langsam wieder, dann wischen die Tropfen ihre Bahn frei
    gl.blendFunc(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA);
    this.#use("fill", `#version 300 es\nprecision mediump float; uniform vec4 uC; out vec4 o; void main() { o = uC; }`, fog, { "uC": [1, 1, 1, fresh ? 1 : this.#float ? dt * 0.075 : 0] }, []);
    this.#use("drop", DROP_FRAG, fog, { uRes: [this.w, this.h], uWipe: 0.85 }, [], n);
    gl.bindFramebuffer(gl.FRAMEBUFFER, drops.fbo);
    gl.clearColor(0, 0, 0, 0);
    gl.clear(gl.COLOR_BUFFER_BIT);
    gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
    this.#use("drop", DROP_FRAG, drops, { uRes: [this.w, this.h], uWipe: 0 }, [], n);
    gl.disable(gl.BLEND);
  }

  /** Zwei Stufen Unschärfe: weich (1) und Milchglas (2) */
  #blur(src: WebGLTexture, name: string, w: number, h: number) {
    const run = (from: WebGLTexture, to: Target, x: number, y: number) => this.#use("blur", BLUR, to, { uTex: this.#bind(0, from), uDir: [x, y] }, ["uTex"]);
    const a = this.#target(name + "a", w, h);
    const b = this.#target(name + "1", w, h);
    run(src, a, 1.4 / w, 0);
    run(a.tex, b, 0, 1.4 / h);
    const w2 = Math.max(2, Math.round(w / 4));
    const h2 = Math.max(2, Math.round(h / 4));
    const c = this.#target(name + "c", w2, h2);
    const d = this.#target(name + "2", w2, h2);
    run(b.tex, c, 1 / w2, 0);
    run(c.tex, d, 0, 1 / h2);
    run(d.tex, c, 1.3 / w2, 0);
    run(c.tex, d, 0, 1.3 / h2);
  }

  #texture(): WebGLTexture {
    const gl = this.#gl;
    const t = gl.createTexture();
    gl.activeTexture(gl.TEXTURE7);
    gl.bindTexture(gl.TEXTURE_2D, t);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.MIRRORED_REPEAT);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.MIRRORED_REPEAT);
    return t;
  }

  #target(name: string, w: number, h: number, float = false): Target {
    const gl = this.#gl;
    const had = this.#targets.get(name);
    if (had && had.w === w && had.h === h) return had;
    if (had) {
      gl.deleteTexture(had.tex);
      gl.deleteFramebuffer(had.fbo);
    }
    const tex = this.#texture();
    gl.texImage2D(gl.TEXTURE_2D, 0, float ? gl.RGBA16F : gl.RGBA8, w, h, 0, gl.RGBA, float ? gl.HALF_FLOAT : gl.UNSIGNED_BYTE, null);
    const fbo = gl.createFramebuffer();
    gl.bindFramebuffer(gl.FRAMEBUFFER, fbo);
    gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, tex, 0);
    if (name === "fog") {
      gl.clearColor(1, 1, 1, 1);
      gl.clear(gl.COLOR_BUFFER_BIT);
    }
    const t = { tex, fbo, w, h };
    this.#targets.set(name, t);
    return t;
  }

  #use(name: string, frag: string, to: Target | null, values: Record<string, Uniform>, ints: string[], drops = -1) {
    const gl = this.#gl;
    let prog = this.#progs.get(name);
    if (!prog) {
      const p = gl.createProgram();
      for (const [type, src] of [[gl.VERTEX_SHADER, drops < 0 ? VERT : DROP_VERT], [gl.FRAGMENT_SHADER, frag]] as const) {
        const s = gl.createShader(type)!;
        gl.shaderSource(s, src);
        gl.compileShader(s);
        gl.attachShader(p, s);
      }
      gl.bindAttribLocation(p, 0, "a");
      gl.bindAttribLocation(p, 1, "drop");
      gl.bindAttribLocation(p, 2, "stretch");
      gl.linkProgram(p);
      if (!gl.getProgramParameter(p, gl.LINK_STATUS)) {
        const log = (gl.getAttachedShaders(p) ?? []).map((s) => gl.getShaderInfoLog(s)).join("\n");
        throw new Error(`Shader ${name}: ${gl.getProgramInfoLog(p)} ${log}`);
      }
      prog = { p, at: new Map() };
      this.#progs.set(name, prog);
    }
    gl.useProgram(prog.p);
    for (const [key, val] of Object.entries(values)) {
      let at = prog.at.get(key);
      if (at === undefined) prog.at.set(key, (at = gl.getUniformLocation(prog.p, key)));
      if (!at) continue;
      if (typeof val === "number") ints.includes(key) ? gl.uniform1i(at, val) : gl.uniform1f(at, val);
      else if (key === "uInfo[0]" || val.length === 2) gl.uniform2fv(at, val);
      else gl.uniform4fv(at, val);
    }
    gl.bindFramebuffer(gl.FRAMEBUFFER, to?.fbo ?? null);
    gl.viewport(0, 0, to?.w ?? this.canvas.width, to?.h ?? this.canvas.height);
    if (drops < 0) {
      gl.bindVertexArray(this.#quad);
      gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
    } else if (drops > 0) {
      gl.bindVertexArray(this.#dropVao);
      gl.drawArraysInstanced(gl.TRIANGLE_STRIP, 0, 4, drops);
    }
  }
}
