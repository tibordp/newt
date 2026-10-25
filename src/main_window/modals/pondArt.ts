/// The pond's scenery and effects: everything on the board but the newt.
/// A sunlit pond in a light theme, a moonlit one in a dark theme.

export const GRID = 20;
export const CELL = 18;
export const BOARD = GRID * CELL;

export type Point = { x: number; y: number };

export const centre = (p: Point): [number, number] => [
  p.x * CELL + CELL / 2,
  p.y * CELL + CELL / 2,
];

// The app icon's colours.
export const CRIMSON = "#aa0000";
export const SUN = "255, 204, 0";

type Palette = {
  shallow: string;
  deep: string;
  caustic: [number, number, number];
  causticAlpha: number;
  grid: string;
  pad: string;
  padEdge: string;
  padVein: string;
  flower: string;
  ripple: string;
  rippleAlpha: number;
  // The sun's or the moon's reflection.
  light: string;
  fish: string;
};

const DAY: Palette = {
  // Deep enough that the icon's yellow around it reads as a frame.
  shallow: "#2c7480",
  deep: "#0e3448",
  caustic: [255, 250, 210],
  causticAlpha: 0.22,
  grid: "rgba(255, 255, 255, 0.07)",
  pad: "#58a834",
  padEdge: "#33711c",
  padVein: "rgba(200, 240, 150, 0.55)",
  flower: "#f5a8c8",
  ripple: "235, 255, 250",
  rippleAlpha: 0.55,
  light: SUN,
  fish: "rgba(8, 40, 45, 0.3)",
};

const NIGHT: Palette = {
  shallow: "#15384f",
  deep: "#06172a",
  caustic: [150, 190, 255],
  causticAlpha: 0.1,
  grid: "rgba(255, 255, 255, 0.04)",
  pad: "#2f6424",
  padEdge: "#1a3d13",
  padVein: "rgba(130, 180, 100, 0.4)",
  flower: "#c98bb0",
  ripple: "150, 200, 240",
  rippleAlpha: 0.35,
  light: "225, 235, 255",
  fish: "rgba(0, 0, 0, 0.4)",
};

type Pad = {
  x: number;
  y: number;
  r: number;
  angle: number;
  spin: number;
  flower: boolean;
  drift: number;
};
type Fish = { x: number; y: number; vx: number; vy: number; size: number };
type Glint = {
  x: number;
  y: number;
  vx: number;
  vy: number;
  born: number;
  life: number;
};
type Ripple = { x: number; y: number; born: number };
type Spark = { vx: number; vy: number; colour: string };
type Burst = { x: number; y: number; born: number; sparks: Spark[] };
type Bubble = { x: number; y: number; born: number; r: number };
type Popup = { text: string; x: number; y: number; born: number };

export type Scene = {
  night: boolean;
  palette: Palette;
  pads: Pad[];
  fish: Fish[];
  nextFish: number;
  glints: Glint[];
  ripples: Ripple[];
  nextRipple: number;
  bursts: Burst[];
  bubbles: Bubble[];
  popups: Popup[];
  caustics: HTMLCanvasElement;
  last: number;
};

const CAUSTIC_RES = 60;
const RIPPLE_LIFE = 2600;
const BURST_LIFE = 600;
const BUBBLE_LIFE = 900;
const POPUP_LIFE = 1100;

const random = (min: number, max: number) => min + Math.random() * (max - min);

function glint(now: number, night: boolean): Glint {
  return {
    x: random(0, BOARD),
    y: random(0, BOARD),
    vx: night ? random(-6, 6) : 0,
    vy: night ? random(-6, 6) : 0,
    born: now,
    life: random(1600, 3800),
  };
}

export function newScene(now: number, night: boolean): Scene {
  const caustics = document.createElement("canvas");
  caustics.width = caustics.height = CAUSTIC_RES;
  return {
    night,
    palette: night ? NIGHT : DAY,
    pads: Array.from({ length: 7 }, (_, i) => ({
      x: random(0, BOARD),
      y: random(0, BOARD),
      r: random(9, 17),
      angle: random(0, Math.PI * 2),
      spin: random(-0.06, 0.06),
      flower: i < 2,
      drift: random(0, Math.PI * 2),
    })),
    fish: [],
    nextFish: now + random(2000, 5000),
    // Already part-way through their lives, so they don't all rise at once.
    glints: Array.from({ length: night ? 14 : 22 }, () =>
      glint(now - random(0, 3000), night),
    ),
    ripples: [],
    nextRipple: now + 400,
    bursts: [],
    bubbles: [],
    popups: [],
    caustics,
    last: now,
  };
}

/// Whether `el`'s background is dark, from its computed colour, whichever
/// way the engine spells it (`rgb(…)` in 0–255, `color(srgb …)` in 0–1).
export function onDark(el: Element): boolean {
  const colour = getComputedStyle(el).backgroundColor;
  const [r, g, b] = (colour.match(/[\d.]+/g) ?? []).map(Number);
  const scale = colour.startsWith("color(") ? 1 : 255;
  return (0.2126 * r + 0.7152 * g + 0.0722 * b) / scale < 0.5;
}

/// Light through moving water: the bright lines where waves focus it,
/// drawn small and scaled up soft.
function drawCaustics(ctx: CanvasRenderingContext2D, s: Scene, now: number) {
  const c = s.caustics.getContext("2d");
  if (!c) return;
  const image = c.createImageData(CAUSTIC_RES, CAUSTIC_RES);
  const t = now / 1000;
  const [r, g, b] = s.palette.caustic;
  const alpha = 255 * s.palette.causticAlpha;
  for (let y = 0; y < CAUSTIC_RES; y++) {
    for (let x = 0; x < CAUSTIC_RES; x++) {
      const u = (x / CAUSTIC_RES) * Math.PI * 4;
      const v = (y / CAUSTIC_RES) * Math.PI * 4;
      const wave =
        Math.sin(u + t * 0.7) +
        Math.sin(v * 1.3 - t * 0.5) +
        Math.sin((u + v) * 0.7 + t * 0.6) +
        Math.sin(Math.hypot(u - 6, v - 6) * 0.9 - t * 0.8);
      const bright = Math.max(0, 1 - Math.abs(wave) * 0.55) ** 5;
      const i = (y * CAUSTIC_RES + x) * 4;
      image.data[i] = r;
      image.data[i + 1] = g;
      image.data[i + 2] = b;
      image.data[i + 3] = bright * alpha;
    }
  }
  c.putImageData(image, 0, 0);
  ctx.imageSmoothingEnabled = true;
  ctx.drawImage(s.caustics, 0, 0, BOARD, BOARD);
}

/// The sun, or the moon, on the water: a glow and a few shimmering streaks.
function drawReflection(ctx: CanvasRenderingContext2D, s: Scene, now: number) {
  const x = BOARD * 0.76;
  const y = BOARD * 0.2;
  const light = s.palette.light;
  const glow = ctx.createRadialGradient(x, y, 0, x, y, 80);
  glow.addColorStop(0, `rgba(${light}, ${s.night ? 0.28 : 0.38})`);
  glow.addColorStop(1, `rgba(${light}, 0)`);
  ctx.fillStyle = glow;
  ctx.fillRect(x - 80, y - 80, 160, 160);
  ctx.lineCap = "round";
  ctx.lineWidth = 2;
  // Broken streaks, each row in pieces that drift and flicker apart.
  for (let k = 0; k < 6; k++) {
    const sy = y - 14 + k * 6;
    const width = 26 - Math.abs(k - 2.5) * 5;
    for (let piece = 0; piece < 3; piece++) {
      const flicker = Math.sin(now / 430 + k * 1.9 + piece * 2.3);
      const sx =
        x - width / 2 + (piece * width) / 3 + Math.sin(now / 700 + k) * 3;
      const len = (width / 3) * (0.4 + 0.5 * Math.abs(flicker));
      ctx.strokeStyle = `rgba(${light}, ${0.2 + 0.25 * Math.abs(flicker)})`;
      ctx.beginPath();
      ctx.moveTo(sx, sy);
      ctx.lineTo(sx + len, sy);
      ctx.stroke();
    }
  }
}

function drawGrid(ctx: CanvasRenderingContext2D, s: Scene) {
  ctx.strokeStyle = s.palette.grid;
  ctx.lineWidth = 1;
  ctx.beginPath();
  for (let i = 1; i < GRID; i++) {
    ctx.moveTo(i * CELL + 0.5, 0);
    ctx.lineTo(i * CELL + 0.5, BOARD);
    ctx.moveTo(0, i * CELL + 0.5);
    ctx.lineTo(BOARD, i * CELL + 0.5);
  }
  ctx.stroke();
}

function drawFish(ctx: CanvasRenderingContext2D, s: Scene, now: number) {
  const dt = (now - s.last) / 1000;
  if (now >= s.nextFish) {
    const fromLeft = Math.random() < 0.5;
    s.fish.push({
      x: fromLeft ? -20 : BOARD + 20,
      y: random(20, BOARD - 20),
      vx: (fromLeft ? 1 : -1) * random(22, 38),
      vy: random(-6, 6),
      size: random(0.8, 1.3),
    });
    s.nextFish = now + random(7000, 14000);
  }
  s.fish = s.fish.filter((f) => f.x > -30 && f.x < BOARD + 30);
  ctx.fillStyle = s.palette.fish;
  for (const f of s.fish) {
    f.x += f.vx * dt;
    f.y += f.vy * dt;
    const wiggle = Math.sin(now / 140 + f.x) * 0.35;
    ctx.save();
    ctx.translate(f.x, f.y);
    ctx.rotate(Math.atan2(f.vy, f.vx));
    ctx.scale(f.size, f.size);
    ctx.beginPath();
    ctx.ellipse(0, 0, 9, 3.6, 0, 0, Math.PI * 2);
    ctx.fill();
    ctx.rotate(wiggle);
    ctx.beginPath();
    ctx.moveTo(-7, 0);
    ctx.lineTo(-14, -4);
    ctx.lineTo(-14, 4);
    ctx.closePath();
    ctx.fill();
    ctx.restore();
  }
}

function drawPad(
  ctx: CanvasRenderingContext2D,
  s: Scene,
  x: number,
  y: number,
  r: number,
  angle: number,
  flower: boolean,
) {
  const p = s.palette;
  ctx.save();
  ctx.translate(x, y);
  ctx.fillStyle = "rgba(0, 0, 0, 0.18)";
  ctx.beginPath();
  ctx.ellipse(1.5, 2.5, r, r * 0.95, 0, 0, Math.PI * 2);
  ctx.fill();
  ctx.rotate(angle);
  const fill = ctx.createRadialGradient(-r * 0.3, -r * 0.3, 0, 0, 0, r);
  fill.addColorStop(0, p.pad);
  fill.addColorStop(1, p.padEdge);
  ctx.fillStyle = fill;
  ctx.beginPath();
  ctx.moveTo(0, 0);
  ctx.arc(0, 0, r, 0.2, Math.PI * 2 - 0.2);
  ctx.closePath();
  ctx.fill();
  ctx.strokeStyle = p.padVein;
  ctx.lineWidth = 0.8;
  ctx.beginPath();
  for (let k = 1; k < 6; k++) {
    const a = 0.2 + (k / 6) * (Math.PI * 2 - 0.4);
    ctx.moveTo(0, 0);
    ctx.lineTo(Math.cos(a) * r * 0.85, Math.sin(a) * r * 0.85);
  }
  ctx.stroke();
  if (flower) {
    ctx.fillStyle = p.flower;
    for (let k = 0; k < 6; k++) {
      const a = (k / 6) * Math.PI * 2;
      ctx.beginPath();
      ctx.ellipse(
        -r * 0.35 + Math.cos(a) * 3.5,
        -r * 0.2 + Math.sin(a) * 3.5,
        3.6,
        2,
        a,
        0,
        Math.PI * 2,
      );
      ctx.fill();
    }
    ctx.fillStyle = `rgb(${SUN})`;
    ctx.beginPath();
    ctx.arc(-r * 0.35, -r * 0.2, 1.8, 0, Math.PI * 2);
    ctx.fill();
  }
  ctx.restore();
}

function drawRipples(ctx: CanvasRenderingContext2D, s: Scene, now: number) {
  if (now >= s.nextRipple) {
    s.ripples.push({ x: random(0, BOARD), y: random(0, BOARD), born: now });
    s.nextRipple = now + random(900, 2300);
  }
  s.ripples = s.ripples.filter((r) => now - r.born < RIPPLE_LIFE);
  ctx.lineWidth = 1;
  for (const r of s.ripples) {
    const t = (now - r.born) / RIPPLE_LIFE;
    // Two rings, the second trailing the first.
    for (const lag of [0, 0.2]) {
      const u = t - lag;
      if (u <= 0) continue;
      ctx.strokeStyle = `rgba(${s.palette.ripple}, ${s.palette.rippleAlpha * (1 - u)})`;
      ctx.beginPath();
      ctx.arc(r.x, r.y, 3 + u * 32, 0, Math.PI * 2);
      ctx.stroke();
    }
  }
}

function star(ctx: CanvasRenderingContext2D, x: number, y: number, r: number) {
  ctx.beginPath();
  ctx.moveTo(x, y - r);
  ctx.quadraticCurveTo(x, y, x + r, y);
  ctx.quadraticCurveTo(x, y, x, y + r);
  ctx.quadraticCurveTo(x, y, x - r, y);
  ctx.quadraticCurveTo(x, y, x, y - r);
  ctx.fill();
}

/// Sun glints by day, fireflies by night.
function drawGlints(ctx: CanvasRenderingContext2D, s: Scene, now: number) {
  const dt = (now - s.last) / 1000;
  for (let i = 0; i < s.glints.length; i++) {
    const g = s.glints[i];
    const u = (now - g.born) / g.life;
    if (u >= 1) {
      s.glints[i] = glint(now, s.night);
      continue;
    }
    if (u < 0) continue;
    const a = Math.sin(u * Math.PI);
    if (s.night) {
      g.x += g.vx * dt;
      g.y += g.vy * dt;
      const glow = ctx.createRadialGradient(g.x, g.y, 0, g.x, g.y, 7);
      glow.addColorStop(0, `rgba(215, 255, 110, ${0.9 * a})`);
      glow.addColorStop(1, "rgba(215, 255, 110, 0)");
      ctx.fillStyle = glow;
      ctx.fillRect(g.x - 7, g.y - 7, 14, 14);
    } else {
      ctx.fillStyle = `rgba(${SUN}, ${0.85 * a})`;
      star(ctx, g.x, g.y, 1.5 + 3 * a);
    }
  }
}

/// The water and everything under or floating on it, under the newt.
export function drawScene(
  ctx: CanvasRenderingContext2D,
  s: Scene,
  now: number,
) {
  const water = ctx.createLinearGradient(0, 0, BOARD, BOARD);
  water.addColorStop(0, s.palette.shallow);
  water.addColorStop(1, s.palette.deep);
  ctx.fillStyle = water;
  ctx.fillRect(0, 0, BOARD, BOARD);
  drawCaustics(ctx, s, now);
  drawReflection(ctx, s, now);
  drawGrid(ctx, s);
  drawFish(ctx, s, now);
  const t = now / 1000;
  for (const p of s.pads) {
    drawPad(
      ctx,
      s,
      p.x + Math.sin(t * 0.3 + p.drift) * 3,
      p.y + Math.cos(t * 0.25 + p.drift) * 3,
      p.r,
      p.angle + t * p.spin,
      p.flower,
    );
  }
  drawRipples(ctx, s, now);
  drawGlints(ctx, s, now);
}

/// The meal, on a lily pad of its own: it pops up with a splash, breathes
/// in a golden glow, bobs, and has sparkles circling it.
export function drawMeal(
  ctx: CanvasRenderingContext2D,
  s: Scene,
  p: Point,
  image: HTMLImageElement | null,
  born: number,
  now: number,
) {
  const [cx, cy0] = centre(p);
  // A frame's time can fall a little before the meal was served.
  const age = Math.min(1, Math.max(0, (now - born) / 380));
  // Ease out with an overshoot, so it lands with a little bounce.
  const pop = Math.max(0, 1 + 2.7 * (age - 1) ** 3 + 1.7 * (age - 1) ** 2);
  const pulse = Math.sin(now / 260);
  const cy = cy0 + Math.sin(now / 420) * 1.2;

  drawPad(ctx, s, cx, cy0 + 1, CELL * 0.85 * pop, now / 4000, false);

  const glow = CELL * (1.15 + 0.15 * pulse) * pop;
  const gradient = ctx.createRadialGradient(cx, cy, 0, cx, cy, glow);
  gradient.addColorStop(0, `rgba(${SUN}, 0.55)`);
  gradient.addColorStop(1, `rgba(${SUN}, 0)`);
  ctx.fillStyle = gradient;
  ctx.beginPath();
  ctx.arc(cx, cy, glow, 0, Math.PI * 2);
  ctx.fill();

  // Half again as big as a cell, spilling over its neighbours.
  const size = CELL * (1.45 + 0.08 * pulse) * pop;
  if (image) {
    ctx.drawImage(image, cx - size / 2, cy - size / 2, size, size);
  } else {
    drawFolder(ctx, cx, cy, size);
  }

  ctx.fillStyle = `rgba(${SUN}, 0.95)`;
  for (let k = 0; k < 3; k++) {
    const a = now / 700 + (k * Math.PI * 2) / 3;
    star(
      ctx,
      cx + Math.cos(a) * CELL * 1.05,
      cy + Math.sin(a) * CELL * 1.05,
      2 + Math.sin(now / 200 + k) * 0.8,
    );
  }
}

// On the menu when no other file manager is installed.
function drawFolder(
  ctx: CanvasRenderingContext2D,
  cx: number,
  cy: number,
  size: number,
) {
  const x = cx - size / 2;
  const y = cy - size / 2 + size * 0.15;
  ctx.fillStyle = "#d4aa00";
  ctx.fillRect(x, y, size * 0.4, size * 0.18);
  ctx.fillStyle = `rgb(${SUN})`;
  ctx.fillRect(x, y + size * 0.12, size, size * 0.6);
}

/// What a meal sets off where it was: a splash ring, sparks, and the name
/// of what was eaten, rising.
export function splash(s: Scene, at: Point, name: string, now: number) {
  const [x, y] = centre(at);
  s.ripples.push({ x, y, born: now });
  s.bursts.push({
    x,
    y,
    born: now,
    sparks: Array.from({ length: 16 }, (_, i) => {
      const angle = (i / 16) * Math.PI * 2 + random(0, 0.4);
      const speed = random(40, 95);
      return {
        vx: Math.cos(angle) * speed,
        vy: Math.sin(angle) * speed,
        colour: i % 3 === 0 ? CRIMSON : `rgb(${SUN})`,
      };
    }),
  });
  s.popups.push({ text: `+1 ${name}`, x, y: y - CELL * 0.6, born: now });
}

/// A bubble or two where the newt's tail just left.
export function wake(s: Scene, at: Point, now: number) {
  if (Math.random() < 0.5) return;
  const [x, y] = centre(at);
  s.bubbles.push({
    x: x + random(-4, 4),
    y: y + random(-4, 4),
    born: now,
    r: random(1.2, 2.6),
  });
}

/// The effects above the newt: sparks, bubbles, rising names.
export function drawEffects(
  ctx: CanvasRenderingContext2D,
  s: Scene,
  now: number,
) {
  s.bursts = s.bursts.filter((b) => now - b.born < BURST_LIFE);
  for (const b of s.bursts) {
    const t = (now - b.born) / BURST_LIFE;
    const seconds = (now - b.born) / 1000;
    ctx.globalAlpha = 1 - t;
    for (const sp of b.sparks) {
      ctx.fillStyle = sp.colour;
      ctx.beginPath();
      ctx.arc(
        b.x + sp.vx * seconds,
        b.y + sp.vy * seconds,
        2.4 * (1 - t) + 0.6,
        0,
        Math.PI * 2,
      );
      ctx.fill();
    }
  }

  s.bubbles = s.bubbles.filter((b) => now - b.born < BUBBLE_LIFE);
  ctx.lineWidth = 0.8;
  for (const b of s.bubbles) {
    const t = (now - b.born) / BUBBLE_LIFE;
    ctx.globalAlpha = 0.8 * (1 - t);
    ctx.strokeStyle = `rgb(${s.palette.ripple})`;
    ctx.beginPath();
    ctx.arc(b.x, b.y, b.r * (1 + t), 0, Math.PI * 2);
    ctx.stroke();
  }

  s.popups = s.popups.filter((p) => now - p.born < POPUP_LIFE);
  ctx.font = "600 11px system-ui, -apple-system, sans-serif";
  ctx.textAlign = "center";
  ctx.lineJoin = "round";
  for (const p of s.popups) {
    const t = (now - p.born) / POPUP_LIFE;
    ctx.globalAlpha = t < 0.5 ? 1 : 1 - (t - 0.5) * 2;
    const y = p.y - 22 * (1 - (1 - t) ** 2);
    ctx.strokeStyle = "rgba(0, 0, 0, 0.55)";
    ctx.lineWidth = 3;
    ctx.strokeText(p.text, p.x, y);
    ctx.fillStyle = "#fff";
    ctx.fillText(p.text, p.x, y);
  }
  ctx.globalAlpha = 1;
  s.last = now;
}
