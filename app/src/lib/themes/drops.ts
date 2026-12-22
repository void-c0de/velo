// Regentropfen auf der Scheibe: entstehen, wachsen, laufen los, schlucken kleine und hinterlassen eine Spur.

export interface Drop {
  x: number;
  y: number;
  r: number;
  /** Tempo nach unten in px/s, 0 = haftet */
  v: number;
  /** Radius, ab dem er losläuft */
  hold: number;
  /** Strecke seit dem letzten Spurtropfen */
  gone: number;
}

const MAX = 900;

export class Drops {
  list: Drop[] = [];
  #due = 0;
  constructor(
    public w: number,
    public h: number,
    private rnd: () => number = Math.random,
  ) {}

  resize(w: number, h: number) {
    this.w = w;
    this.h = h;
    this.list = this.list.filter((d) => d.x < w && d.y < h);
  }

  add(x: number, y: number, r: number) {
    if (this.list.length < MAX) this.list.push({ x, y, r, v: 0, hold: 9 + this.rnd() * 7, gone: 0 });
  }

  /** `power` 0 = Niesel, 1 = Wolkenbruch */
  step(dt: number, power: number) {
    const rnd = this.rnd;
    const area = (this.w * this.h) / 1e6;
    this.#due += dt * area * (26 + 150 * power);
    while (this.#due > 1) {
      this.#due--;
      const big = rnd();
      this.add(rnd() * this.w, rnd() * this.h, big > 0.975 ? 9 + rnd() * 7 : 1.4 + big ** 3 * 6);
    }
    for (const d of this.list) {
      if (d.v === 0) {
        if (d.r > d.hold) d.v = 12;
        else if (d.r > 3) d.r += dt * 0.12;
        continue;
      }
      // Schwere Tropfen laufen schneller, dazwischen stocken sie
      const want = (d.r - 5.5) * 40 * (0.35 + rnd() * 1.3);
      d.v = Math.max(5, d.v + (want - d.v) * Math.min(1, dt * 3));
      const way = d.v * dt;
      d.y += way;
      d.x += (rnd() - 0.5) * way * 0.22;
      d.gone += way;
      if (d.gone > d.r * 3.2) {
        d.gone = 0;
        const r = d.r * (0.16 + rnd() * 0.2);
        this.add(d.x + (rnd() - 0.5) * d.r * 0.7, d.y - d.r * 2, r);
        d.r = Math.cbrt(Math.max(0, d.r ** 3 - r ** 3 * 1.6));
      }
      if (d.r < 6) {
        d.v = 0;
        d.hold = d.r + 1.5 + rnd() * 3;
      }
    }
    this.#merge();
    this.list = this.list.filter((d) => d.r > 0 && d.y - d.r < this.h);
  }

  /** Laufende Tropfen nehmen mit, was im Weg liegt */
  #merge() {
    const cell = 42;
    const grid = new Map<number, Drop[]>();
    const key = (x: number, y: number) => (Math.floor(x / cell) << 12) + Math.floor(y / cell);
    for (const d of this.list) {
      const k = key(d.x, d.y);
      const at = grid.get(k);
      if (at) at.push(d);
      else grid.set(k, [d]);
    }
    for (const d of this.list) {
      if (d.v === 0 || d.r <= 0) continue;
      for (let i = -1; i <= 1; i++)
        for (let j = -1; j <= 1; j++)
          for (const o of grid.get(key(d.x + i * cell, d.y + j * cell)) ?? []) {
            if (o === d || o.r <= 0 || o.r > d.r) continue;
            const dx = o.x - d.x;
            const dy = o.y - d.y;
            if (dy < -d.r || dx * dx + dy * dy > (d.r + o.r * 0.5) ** 2) continue;
            d.r = Math.min(21, Math.cbrt(d.r ** 3 + o.r ** 3));
            d.x += dx * 0.2;
            o.r = 0;
          }
    }
  }
}
