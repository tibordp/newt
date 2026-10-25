import { useCallback, useEffect, useRef, useState } from "react";
import { commands } from "../../lib/bindings";
import styles from "./Pond.module.scss";
import {
  BOARD,
  CELL,
  GRID,
  type Point,
  type Scene,
  centre,
  drawEffects,
  drawMeal,
  drawScene,
  newScene,
  onDark,
  splash,
  wake,
} from "./pondArt";

// Above the board the score, below it the keys.
const BAND = 32;
/// The pond's edge, square: the board, its border and the two bands.
export const POND_SIZE = BOARD + 2 + 2 * BAND;

const START_DELAY = 150;
const MIN_DELAY = 65;
const BEST_KEY = "newt.pond.best";
// The most recent meals the bottom row shows; the rest are counted.
const STOMACH = 11;

// The app icon's newt.
const BODY = "#aa0000";
const SHADE = "#800000";

type Status = "ready" | "playing" | "paused" | "over";
type Meal = { name: string; image: HTMLImageElement };

type Game = {
  newt: Point[];
  dir: Point;
  turns: Point[];
  food: Point;
  meal: number;
  delay: number;
  score: number;
  steps: number;
  newBest: boolean;
  // When the meal on the board appeared, and when the last one was eaten.
  served: number;
  chomped: number;
  eaten: string[];
};

const DIRECTIONS: Record<string, Point> = {
  ArrowUp: { x: 0, y: -1 },
  ArrowDown: { x: 0, y: 1 },
  ArrowLeft: { x: -1, y: 0 },
  ArrowRight: { x: 1, y: 0 },
  w: { x: 0, y: -1 },
  s: { x: 0, y: 1 },
  a: { x: -1, y: 0 },
  d: { x: 1, y: 0 },
  k: { x: 0, y: -1 },
  j: { x: 0, y: 1 },
  h: { x: -1, y: 0 },
  l: { x: 1, y: 0 },
};

function readBest(): number {
  try {
    return Number(localStorage.getItem(BEST_KEY)) || 0;
  } catch {
    return 0;
  }
}

function writeBest(best: number) {
  try {
    localStorage.setItem(BEST_KEY, String(best));
  } catch {
    // Private windows and the like keep no best score; nothing is lost.
  }
}

const wrap = (v: number) => (v + GRID) % GRID;

/// The step from `a` to its neighbour `b`, across an edge if it wraps.
function step(a: Point, b: Point): Point {
  const d = (v: number) => (Math.abs(v) > 1 ? -Math.sign(v) : v);
  return { x: d(b.x - a.x), y: d(b.y - a.y) };
}

function freeCell(newt: Point[]): Point {
  for (;;) {
    const p = {
      x: Math.floor(Math.random() * GRID),
      y: Math.floor(Math.random() * GRID),
    };
    if (!newt.some((s) => s.x === p.x && s.y === p.y)) return p;
  }
}

function newGame(meals: number, now: number): Game {
  // Below the middle, clear of the card over the board.
  const y = Math.floor(GRID * 0.75);
  const newt = [5, 4, 3, 2].map((x) => ({ x, y }));
  return {
    newt,
    dir: { x: 1, y: 0 },
    turns: [],
    food: freeCell(newt),
    meal: Math.floor(Math.random() * Math.max(meals, 1)),
    delay: START_DELAY,
    score: 0,
    steps: 0,
    newBest: false,
    served: now,
    chomped: -Infinity,
    eaten: [],
  };
}

// Extracted directly from the Newt icon
const NEWT_BODY = "#b10000"; // Bright crimson top
const NEWT_SHADE = "#7a0000"; // Deep maroon underside & tail tip
const NEWT_HIGHLIGHT = "#ffcd00"; // Golden-yellow leg separation line
const NEWT_SHADOW = "rgba(160, 115, 0, 0.25)"; // Warm ground shadow

function drawNewt(
  ctx: CanvasRenderingContext2D,
  newt: Point[],
  dir: Point,
  phase: number = 0, // Pass e.g. performance.now() * 0.008 or step count
  // `chomp` runs from 1 to 0 over a bite; a dazed newt has crosses for eyes;
  // `steps`, the moves so far, keeps its skin's speckles in place on it.
  {
    chomp = 0,
    dazed = false,
    steps = 0,
  }: { chomp?: number; dazed?: boolean; steps?: number } = {},
) {
  const n = newt.length;
  if (n === 0) return;

  // Profile matches the logo: slender neck, full torso, paddle tail fin, pointed tip
  const thickness = (i: number) => {
    if (i === 1 && n > 3) return CELL * 0.48; // Slight neck taper
    const fromTail = n - 1 - i;
    if (fromTail === 0) return CELL * 0.16; // Pointed tail tip
    if (fromTail === 1) return CELL * 0.44; // Swollen paddle tail fin
    if (fromTail === 2) return CELL * 0.58;
    if (fromTail === 3) return CELL * 0.64;
    return CELL * 0.6;
  };

  const heading = (i: number): Point => {
    if (i === 0) return dir;
    const d = step(newt[i], newt[i - 1]);
    return { x: d.x, y: d.y };
  };

  // Subtle lateral slither for intermediate body segments
  const slitherPoint = (i: number): [number, number] => {
    const [cx, cy] = centre(newt[i]);
    if (i === 0 || i === n - 1 || phase === 0) return [cx, cy];
    const h = heading(i);
    const sway = Math.sin(phase * 1.5 - i * 0.9) * (CELL * 0.07);
    return [cx - h.y * sway, cy + h.x * sway];
  };

  // Stroke helper with an optional perpendicular offset for 2.5D belly shading
  const strokeBody = (widthOffset: number, colour: string, ox = 0, oy = 0) => {
    ctx.strokeStyle = colour;
    for (let i = n - 1; i > 0; i--) {
      const [x, y] = slitherPoint(i);
      const [hx, hy] = slitherPoint(i - 1);
      const d = step(newt[i], newt[i - 1]);

      ctx.lineWidth = thickness(i) + widthOffset;
      ctx.beginPath();
      // Preserve toroidal wrap-around support at board edges
      if (Math.abs(hx - x) > CELL * 1.5 || Math.abs(hy - y) > CELL * 1.5) {
        ctx.moveTo(x + ox, y + oy);
        ctx.lineTo(x + d.x * CELL + ox, y + d.y * CELL + oy);
        ctx.moveTo(hx - d.x * CELL + ox, hy - d.y * CELL + oy);
        ctx.lineTo(hx + ox, hy + oy);
      } else {
        ctx.moveTo(x + ox, y + oy);
        ctx.lineTo(hx + ox, hy + oy);
      }
      ctx.stroke();
    }
  };

  ctx.save();
  ctx.lineCap = "round";
  ctx.lineJoin = "round";

  // 1. Warm drop shadow beneath the newt (like the yellow circle shadow in the icon)
  strokeBody(2, NEWT_SHADOW, 0, CELL * 0.16);

  // 2. Articulated legs with elbow/knee joints and diagonal walking gait
  const legPairs: [number, number][] = [[1, 1]]; // Front shoulders
  const hipIdx = Math.min(n - 2, Math.max(2, Math.round(n * 0.5)));
  if (n >= 5) legPairs.push([hipIdx, -1]); // Back hips

  for (let pIdx = 0; pIdx < legPairs.length; pIdx++) {
    const [segIdx, reach] = legPairs[pIdx];
    const [cx, cy] = slitherPoint(segIdx);
    const h = heading(segIdx);

    for (const side of [-1, 1]) {
      // Diagonal gait: front-left (0, -1) steps with back-right (1, 1)
      const gaitAngle =
        phase + (pIdx === 0 ? 0 : Math.PI) + (side === -1 ? 0 : Math.PI);
      const stride = phase === 0 ? reach * 0.25 : Math.sin(gaitAngle) * 0.35;

      const px = -h.y * side;
      const py = h.x * side;

      // Elbow / knee joint
      const ex = cx + px * CELL * 0.42 - h.x * CELL * 0.08;
      const ey = cy + py * CELL * 0.42 - h.y * CELL * 0.08;

      // Foot / ankle position
      const fx = ex + px * CELL * 0.25 + h.x * (0.22 + stride) * CELL;
      const fy = ey + py * CELL * 0.25 + h.y * (0.22 + stride) * CELL;

      // Golden-yellow separation outline at shoulder/hip (matches icon)
      ctx.strokeStyle = NEWT_HIGHLIGHT;
      ctx.lineWidth = CELL * 0.28 + 1.5;
      ctx.beginPath();
      ctx.moveTo(cx, cy);
      ctx.lineTo(ex, ey);
      ctx.stroke();

      // Maroon leg shading
      ctx.strokeStyle = NEWT_SHADE;
      ctx.lineWidth = CELL * 0.26;
      ctx.beginPath();
      ctx.moveTo(cx, cy);
      ctx.lineTo(ex, ey);
      ctx.lineTo(fx, fy);
      ctx.stroke();

      // Crimson leg fill
      ctx.strokeStyle = NEWT_BODY;
      ctx.lineWidth = CELL * 0.2;
      ctx.beginPath();
      ctx.moveTo(cx, cy);
      ctx.lineTo(ex, ey);
      ctx.lineTo(fx, fy);
      ctx.stroke();

      // 3 spread toes pointing forward/outward like the icon
      const toeBaseAngle = Math.atan2(
        h.y * 0.75 + py * 0.45,
        h.x * 0.75 + px * 0.45,
      );
      for (const spread of [-0.55, 0, 0.55]) {
        const tAngle = toeBaseAngle + spread;
        const toeLen = spread === 0 ? CELL * 0.26 : CELL * 0.2; // Middle toe slightly longer
        ctx.strokeStyle = NEWT_BODY;
        ctx.lineWidth = Math.max(1.4, CELL * 0.08);
        ctx.beginPath();
        ctx.moveTo(fx, fy);
        ctx.lineTo(
          fx + Math.cos(tAngle) * toeLen,
          fy + Math.sin(tAngle) * toeLen,
        );
        ctx.stroke();
      }
    }
  }

  // 3. Two-tone Body: Dark maroon underside + bright crimson upper body
  strokeBody(2, NEWT_SHADE);
  // Lit from above, as the shadow falls below.
  strokeBody(0, NEWT_BODY, 0, -CELL * 0.04);
  // A sheen along the upper side, for roundness: one line, as strokes
  // per segment would overlap at the joints and show there doubled.
  ctx.strokeStyle = "rgba(255, 110, 90, 0.28)";
  ctx.lineWidth = CELL * 0.12;
  ctx.beginPath();
  for (let i = n - 2; i >= 1; i--) {
    const [x, y] = slitherPoint(i);
    const [px, py] = slitherPoint(i + 1);
    const across =
      Math.abs(x - px) > CELL * 1.5 || Math.abs(y - py) > CELL * 1.5;
    if (i === n - 2 || across) ctx.moveTo(x, y - CELL * 0.12);
    else ctx.lineTo(x, y - CELL * 0.12);
  }
  ctx.stroke();

  // The skin's speckles, a few to a segment. Each segment is the move it
  // was made on, so its speckles go along with it instead of shifting.
  const noise = (k: number, j: number) => {
    const x = Math.sin(k * 127.1 + j * 311.7) * 43758.5453;
    return x - Math.floor(x);
  };
  for (let i = 1; i < n - 1; i++) {
    const [x, y] = slitherPoint(i);
    const d = step(newt[i], newt[i - 1]);
    const made = steps - i;
    const half = thickness(i) * 0.32;
    for (let j = 0; j < 4; j++) {
      const along = noise(made, j) * CELL;
      const across = (noise(made, j + 4) * 2 - 1) * half;
      ctx.fillStyle =
        j < 3 ? "rgba(70, 0, 0, 0.35)" : "rgba(255, 150, 120, 0.3)";
      ctx.beginPath();
      ctx.arc(
        x + d.x * along - d.y * across,
        y + d.y * along + d.x * across,
        0.6 + noise(made, j + 8) * 0.6,
        0,
        Math.PI * 2,
      );
      ctx.fill();
    }
  }

  // 4. Wavy Scalloped Tail Crest (starts from the hips down to the tail, like the logo)
  const crestStart = n >= 6 ? hipIdx : 1;
  ctx.fillStyle = NEWT_BODY;
  ctx.strokeStyle = NEWT_SHADE;
  ctx.lineWidth = 1;

  for (let i = crestStart; i < n - 1; i++) {
    const [x, y] = slitherPoint(i);
    const [nx, ny] = slitherPoint(i + 1);
    if (Math.abs(nx - x) > CELL * 1.5 || Math.abs(ny - y) > CELL * 1.5)
      continue;

    const dx = nx - x;
    const dy = ny - y;
    const segLen = Math.hypot(dx, dy) || 1;
    const ux = dx / segLen;
    const uy = dy / segLen;
    // Keep crest on the dorsal (upper) side
    const dorsalSide = ux >= 0 ? -1 : 1;
    const px = -uy * dorsalSide;
    const py = ux * dorsalSide;

    const r = thickness(i) * 0.42;
    const crestHeight = CELL * 0.22;

    // Draw two rounded scalloped bumps per tail segment
    for (const t of [0.25, 0.75]) {
      const bx = x + dx * (t - 0.25) + px * (r * 0.5);
      const by = y + dy * (t - 0.25) + py * (r * 0.5);
      const ex = x + dx * (t + 0.25) + px * (r * 0.5);
      const ey = y + dy * (t + 0.25) + py * (r * 0.5);
      const cpx = x + dx * t + px * (r + crestHeight);
      const cpy = y + dy * t + py * (r + crestHeight);

      ctx.beginPath();
      ctx.moveTo(bx, by);
      ctx.quadraticCurveTo(cpx, cpy, ex, ey);
      ctx.fill();
      ctx.stroke();
    }
  }

  // 5. Pointed Salamander Head & Arched Brow Eyes
  const [hx, hy] = slitherPoint(0);
  ctx.save();
  ctx.translate(hx, hy);
  ctx.rotate(Math.atan2(dir.y, dir.x));

  // Subtle head bob when walking
  const headBob = phase === 0 ? 0 : Math.sin(phase * 2) * (CELL * 0.03);
  ctx.translate(0, headBob);
  ctx.scale(1 + 0.3 * chomp, 1 + 0.3 * chomp);

  const hLen = CELL * 0.56;
  const hBack = CELL * 0.35;
  const hWid = CELL * 0.42;
  // Where the sides meet the snout's rounded tip.
  const nose = hLen - CELL * 0.12;

  ctx.beginPath();
  ctx.moveTo(nose, -hWid * 0.42);
  ctx.bezierCurveTo(
    hLen * 0.4,
    -hWid * 0.9,
    -hBack * 0.4,
    -hWid,
    -hBack,
    -hWid * 0.65,
  );
  ctx.quadraticCurveTo(-hBack * 1.2, 0, -hBack, hWid * 0.65);
  ctx.bezierCurveTo(
    -hBack * 0.4,
    hWid,
    hLen * 0.4,
    hWid * 0.9,
    nose,
    hWid * 0.42,
  );
  ctx.quadraticCurveTo(hLen + CELL * 0.04, 0, nose, -hWid * 0.42);
  ctx.closePath();

  ctx.fillStyle = NEWT_BODY;
  ctx.fill();
  ctx.strokeStyle = NEWT_SHADE;
  ctx.lineWidth = 1.2;
  ctx.stroke();

  // Eyes with the signature arched brow ridge from the icon
  for (const side of [-1, 1]) {
    const ex = CELL * 0.12;
    const ey = side * CELL * 0.19;

    if (dazed) {
      const r = CELL * 0.08;
      ctx.strokeStyle = "#000";
      ctx.lineWidth = 1.3;
      ctx.beginPath();
      ctx.moveTo(ex - r, ey - r);
      ctx.lineTo(ex + r, ey + r);
      ctx.moveTo(ex + r, ey - r);
      ctx.lineTo(ex - r, ey + r);
      ctx.stroke();
      continue;
    }

    // Arched brow line
    ctx.strokeStyle = "#000";
    ctx.lineWidth = Math.max(1.2, CELL * 0.065);
    ctx.beginPath();
    ctx.arc(
      ex,
      ey + side * (CELL * 0.03),
      CELL * 0.13,
      side > 0 ? Math.PI * 1.15 : Math.PI * 0.15,
      side > 0 ? Math.PI * 1.85 : Math.PI * 0.85,
    );
    ctx.stroke();

    // Dark pupil
    ctx.fillStyle = "#000";
    ctx.beginPath();
    ctx.ellipse(ex, ey, CELL * 0.08, CELL * 0.06, 0, 0, Math.PI * 2);
    ctx.fill();
  }

  ctx.restore();
  ctx.restore();
}

/// A newt in a pond, eating the other file managers installed here; it
/// grows with each, and the pond wraps around at its edges. Keys go to the
/// window, so they get there before the dialog's own Esc.
export default function Pond({ onExit }: { onExit: () => void }) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const meals = useRef<Meal[]>([]);
  // A stand-in until the icons are in and `restart` serves the first meal.
  const game = useRef<Game>(newGame(0, 0));
  // The pond's own time, which stands still unless a game is in play: the
  // frames' time less every stop so far.
  const pausedFor = useRef(0);
  const pausedAt = useRef<number | null>(null);
  const clock = useCallback(() => performance.now() - pausedFor.current, []);
  const [status, setStatus] = useState<Status>("ready");
  const [score, setScore] = useState(0);
  const [best, setBest] = useState(readBest);
  const bestRef = useRef(best);
  const [menu, setMenu] = useState<string | null>(null);
  const [eaten, setEaten] = useState<string[]>([]);
  const statusRef = useRef(status);
  statusRef.current = status;
  const scene = useRef<Scene | null>(null);

  const draw = useCallback((now: number) => {
    const canvas = canvasRef.current;
    const ctx = canvas?.getContext("2d");
    if (!canvas || !ctx) return;
    scene.current ??= newScene(now, onDark(canvas.parentElement!));
    const ratio = window.devicePixelRatio || 1;
    ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
    const g = game.current;
    drawScene(ctx, scene.current, now);
    drawMeal(
      ctx,
      scene.current,
      g.food,
      meals.current[g.meal]?.image ?? null,
      g.served,
      now,
    );
    // A half stride a move, so the legs alternate at any speed; at rest
    // before the first move.
    drawNewt(
      ctx,
      g.newt,
      g.dir,
      g.steps === 0 ? 0 : g.steps * Math.PI + Math.PI / 2,
      {
        steps: g.steps,
        chomp: Math.max(0, 1 - (now - g.chomped) / 180),
        dazed: statusRef.current === "over",
      },
    );
    drawEffects(ctx, scene.current, now);
  }, []);

  // Only a game in play moves the pond. Otherwise one frame stays on the
  // canvas: the newt waiting, paused, or dazed when it's over.
  useEffect(() => {
    if (status !== "playing") {
      draw(clock());
      // From one stop to another (over, then ready), the first one counts.
      pausedAt.current ??= performance.now();
      return;
    }
    if (pausedAt.current !== null) {
      pausedFor.current += performance.now() - pausedAt.current;
      pausedAt.current = null;
    }
    let frame = 0;
    const loop = (now: number) => {
      draw(now - pausedFor.current);
      frame = requestAnimationFrame(loop);
    };
    frame = requestAnimationFrame(loop);
    return () => cancelAnimationFrame(frame);
  }, [draw, clock, status]);

  const restart = useCallback(() => {
    game.current = newGame(meals.current.length, clock());
    setScore(0);
    setEaten([]);
    setMenu(meals.current[game.current.meal]?.name ?? null);
    setStatus("ready");
    // Already waiting, the pond wouldn't redraw for the new game by itself.
    draw(clock());
  }, [clock, draw]);

  useEffect(() => {
    let cancelled = false;
    commands.peerIcons().then(async (result) => {
      const peers = result.status === "ok" ? result.data : [];
      const loaded = await Promise.all(
        peers.map(
          (p) =>
            new Promise<Meal | null>((resolve) => {
              const image = new Image();
              image.onload = () => resolve({ name: p.name, image });
              image.onerror = () => resolve(null);
              image.src = p.icon;
            }),
        ),
      );
      if (cancelled) return;
      meals.current = loaded.filter((m) => m !== null);
      restart();
    });
    return () => {
      cancelled = true;
    };
  }, [restart]);

  const advance = useCallback(() => {
    const g = game.current;
    g.dir = g.turns.shift() ?? g.dir;
    const head = {
      x: wrap(g.newt[0].x + g.dir.x),
      y: wrap(g.newt[0].y + g.dir.y),
    };
    const eating = head.x === g.food.x && head.y === g.food.y;
    // The tail moves out of the way unless the newt is growing.
    const body = eating ? g.newt : g.newt.slice(0, -1);
    if (body.some((s) => s.x === head.x && s.y === head.y)) {
      setStatus("over");
      return;
    }
    const tail = g.newt[g.newt.length - 1];
    g.newt = [head, ...body];
    g.steps += 1;
    const now = clock();
    if (scene.current && !eating) wake(scene.current, tail, now);
    if (eating) {
      const name = meals.current[g.meal]?.name ?? "folder";
      if (scene.current) splash(scene.current, head, name, now);
      g.chomped = now;
      g.eaten = [...g.eaten, name];
      setEaten(g.eaten);
      g.score += 1;
      setScore(g.score);
      if (g.score > bestRef.current) {
        g.newBest = true;
        bestRef.current = g.score;
        setBest(g.score);
        writeBest(g.score);
      }
      g.food = freeCell(g.newt);
      g.served = now;
      g.meal = Math.floor(Math.random() * Math.max(meals.current.length, 1));
      g.delay = Math.max(MIN_DELAY, g.delay - 4);
      setMenu(meals.current[g.meal]?.name ?? null);
    }
  }, [clock]);

  useEffect(() => {
    if (status !== "playing") return;
    let timer = 0;
    const tick = () => {
      advance();
      timer = window.setTimeout(tick, game.current.delay);
    };
    timer = window.setTimeout(tick, game.current.delay);
    return () => window.clearTimeout(timer);
  }, [status, advance]);

  // Pauses while the window is in the background.
  useEffect(() => {
    const pause = () => setStatus((s) => (s === "playing" ? "paused" : s));
    const onVisibility = () => document.hidden && pause();
    window.addEventListener("blur", pause);
    document.addEventListener("visibilitychange", onVisibility);
    return () => {
      window.removeEventListener("blur", pause);
      document.removeEventListener("visibilitychange", onVisibility);
    };
  }, []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.ctrlKey || e.metaKey || e.altKey) return;
      const turn = DIRECTIONS[e.key.length === 1 ? e.key.toLowerCase() : e.key];
      let handled = true;
      if (e.key === "Escape") {
        onExit();
      } else if (turn && (status === "ready" || status === "playing")) {
        const g = game.current;
        const last = g.turns[g.turns.length - 1] ?? g.dir;
        const reverses = last.x === -turn.x && last.y === -turn.y;
        if (!reverses && g.turns.length < 2) g.turns.push(turn);
        if (status === "ready") setStatus("playing");
      } else if (
        e.key === " " &&
        (status === "playing" || status === "paused")
      ) {
        setStatus(status === "playing" ? "paused" : "playing");
      } else if (e.key === "Enter" && status === "over") {
        restart();
      } else {
        handled = !!turn;
      }
      if (handled) {
        e.preventDefault();
        e.stopPropagation();
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [status, onExit, restart]);

  const ratio = window.devicePixelRatio || 1;
  const verdict = `${score} file manager${score === 1 ? "" : "s"}`;
  const iconOf = (name: string) =>
    meals.current.find((m) => m.name === name)?.image.src;
  const tally = Object.entries(
    eaten.reduce<Record<string, number>>((counts, name) => {
      counts[name] = (counts[name] ?? 0) + 1;
      return counts;
    }, {}),
  )
    .sort((a, b) => b[1] - a[1])
    .slice(0, 6);

  return (
    <div
      className={styles.pond}
      style={{ width: POND_SIZE, height: POND_SIZE }}
    >
      <div className={styles.band}>
        <span className={styles.stat}>
          <b>{score}</b> devoured
        </span>
        {menu && (
          <span className={styles.menu}>
            Next up:
            {iconOf(menu) && <img src={iconOf(menu)} alt="" />}
            {menu}
          </span>
        )}
        <span className={styles.stat}>
          <b>{best}</b> best
        </span>
      </div>
      <div className={styles.board}>
        <canvas
          ref={canvasRef}
          width={BOARD * ratio}
          height={BOARD * ratio}
          style={{ width: BOARD, height: BOARD }}
          tabIndex={0}
          autoFocus
          aria-label="Pond"
        />
        {status !== "playing" && (
          <div className={styles.card}>
            {status === "ready" && (
              <>
                <div className={styles.title}>Newt is hungry</div>
                <div className={styles.keyRow}>
                  <Keys keys={["←", "↑", "↓", "→"]} /> to start
                </div>
                <div className={styles.aside}>WASD and hjkl work too</div>
              </>
            )}
            {status === "paused" && (
              <>
                <div className={styles.title}>Paused</div>
                <div className={styles.keyRow}>
                  <Keys keys={["Space"]} /> to resume
                </div>
              </>
            )}
            {status === "over" && (
              <>
                <div className={styles.title}>Newt ate {verdict}</div>
                {game.current.newBest && (
                  <div className={styles.best}>New best!</div>
                )}
                {tally.length > 0 && (
                  <div className={styles.tally}>
                    {tally.map(([name, count]) => (
                      <span key={name} title={name}>
                        {iconOf(name) && <img src={iconOf(name)} alt="" />}×
                        {count}
                      </span>
                    ))}
                  </div>
                )}
                <div className={styles.keyRow}>
                  <Keys keys={["Enter"]} /> to play again
                </div>
              </>
            )}
          </div>
        )}
      </div>
      <div className={styles.band}>
        <span className={styles.stomach} aria-label="Eaten">
          {eaten.length > STOMACH && (
            <span className={styles.more}>+{eaten.length - STOMACH}</span>
          )}
          {eaten.slice(-STOMACH).map((name, i) => (
            // Keyed by meal, so the newest is a new element and pops in.
            <img
              key={Math.max(0, eaten.length - STOMACH) + i}
              src={iconOf(name)}
              alt={name}
              title={name}
            />
          ))}
        </span>
        <span className={styles.keys}>
          <span className={styles.keyRow}>
            <Keys keys={["Space"]} /> pause
          </span>
          <span className={styles.keyRow}>
            <Keys keys={["Esc"]} /> quit
          </span>
        </span>
      </div>
    </div>
  );
}

function Keys({ keys }: { keys: string[] }) {
  return (
    <span className={styles.keyGroup}>
      {keys.map((key) => (
        <kbd key={key}>{key}</kbd>
      ))}
    </span>
  );
}
