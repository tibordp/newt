import { type CSSProperties, useRef, useState } from "react";
import { commands } from "../../lib/bindings";
import { safe } from "../../lib/ipc";
import { CommonDialogProps, ModalDataOf } from "./ModalContent";
import {
  DialogShell,
  DialogHeader,
  DialogBody,
  DialogFooter,
} from "./primitives";
import styles from "./About.module.scss";
// The bundle's, sharp on a high-density screen.
import appIcon from "../../../src-tauri/icons/icon.png";
// The icon's newt alone, to stay on top while its sun rises.
import newtArt from "../../assets/newt.png";
import Pond, { POND_SIZE } from "./Pond";

type AboutProps = CommonDialogProps & ModalDataOf<"about">;

export default function About({
  version,
  git_revision,
  target_triple,
  cancel,
  context,
}: AboutProps) {
  // About and the pond take turns in the stage, which grows from one's
  // size to the other's: set to the size it has, then to the one it's
  // going to, and the rest waits for the transition to end.
  const [stage, setStage] = useState<
    "about" | "growing" | "pond" | "shrinking"
  >("about");
  const [size, setSize] = useState<{ width: number; height: number } | null>(
    null,
  );
  const stageRef = useRef<HTMLDivElement>(null);
  const aboutSize = useRef({ width: 0, height: 0 });
  // Each click on the icon wiggles it harder. After the third wiggle a sun
  // rises from the middle of the icon's disc, under its newt, until it fills
  // the dialog, while About blurs away and the dialog grows into the pond.
  const [clicks, setClicks] = useState(0);
  const [sunrise, setSunrise] = useState<{
    top: number;
    size: number;
    scale: number;
  } | null>(null);

  const resize = (
    to: { width: number; height: number },
    next: typeof stage,
  ) => {
    const el = stageRef.current!;
    const from = { width: el.offsetWidth, height: el.offsetHeight };
    // What's in the stage is about to go; focus stays in the dialog.
    el.focus();
    const instant =
      window.matchMedia("(prefers-reduced-motion: reduce)").matches ||
      (from.width === to.width && from.height === to.height);
    if (instant) {
      setSize(next === "growing" ? to : null);
      setStage(next === "growing" ? "pond" : "about");
      return;
    }
    setSize(from);
    setStage(next);
    requestAnimationFrame(() => requestAnimationFrame(() => setSize(to)));
  };

  const openPond = () => {
    const el = stageRef.current!;
    aboutSize.current = { width: el.offsetWidth, height: el.offsetHeight };
    resize({ width: POND_SIZE, height: POND_SIZE }, "growing");
  };

  const onTransitionEnd = (e: React.TransitionEvent) => {
    // Width and height end together; the first moves the stage on.
    if (e.target !== stageRef.current) return;
    if (stage === "growing") {
      setStage("pond");
      setClicks(0);
    }
    if (stage === "shrinking") {
      setStage("about");
      setSize(null);
    }
  };

  const versionLine = [`v${version}`, git_revision && `(${git_revision})`]
    .filter(Boolean)
    .join(" ");

  return (
    <DialogShell>
      <DialogHeader title="About Newt" srOnlyTitle />
      <div
        ref={stageRef}
        className={
          stage === "shrinking"
            ? `${styles.stage} ${styles.shrinking}`
            : styles.stage
        }
        style={size ?? undefined}
        tabIndex={-1}
        onTransitionEnd={onTransitionEnd}
      >
        {(stage === "about" || stage === "growing") && (
          <div className={stage === "growing" ? styles.fading : styles.about}>
            <DialogBody className={styles.body}>
              <img
                src={appIcon}
                alt="Newt"
                width={96}
                height={96}
                // Keyed by click, so each one starts its wiggle afresh.
                key={clicks}
                onClick={() => {
                  if (clicks >= 3) return;
                  const reduced = window.matchMedia(
                    "(prefers-reduced-motion: reduce)",
                  ).matches;
                  if (clicks === 2 && reduced) openPond();
                  else setClicks(clicks + 1);
                }}
                onAnimationEnd={(e) => {
                  if (clicks < 3) return;
                  const rect = e.currentTarget.getBoundingClientRect();
                  const top =
                    rect.top - stageRef.current!.getBoundingClientRect().top;
                  // From the icon's disc, most of its width, to the pond's
                  // farthest corner.
                  const middle = top + rect.height / 2;
                  const reach = Math.hypot(
                    POND_SIZE / 2,
                    Math.max(middle, POND_SIZE - middle),
                  );
                  setSunrise({
                    top,
                    size: rect.width,
                    scale: (2 * reach) / (rect.width * 0.8),
                  });
                  openPond();
                }}
                className={clicks > 0 ? styles.wiggle : styles.icon}
                style={
                  {
                    "--wiggle": `${[0, 6, 14, 26][clicks]}deg`,
                  } as CSSProperties
                }
              />
              <div>
                <div className={styles.appName}>Newt</div>
                <div className={styles.tagline}>
                  A keyboard-centric dual-pane file manager
                </div>
              </div>
              <div className={`${styles.buildInfo} selectable`}>
                <div>{versionLine}</div>
                <div>{target_triple}</div>
              </div>
              <div className={styles.links}>
                <button
                  type="button"
                  onClick={() => safe(commands.openUrl("https://newt-fm.org"))}
                >
                  Website
                </button>
                <button
                  type="button"
                  onClick={() =>
                    safe(commands.openUrl("https://newt-fm.org/docs/"))
                  }
                >
                  Documentation
                </button>
                <button
                  type="button"
                  onClick={() =>
                    safe(commands.openUrl("https://github.com/tibordp/newt"))
                  }
                >
                  GitHub
                </button>
              </div>
              <div className={styles.license}>
                GNU General Public License v3.0 or later
              </div>
            </DialogBody>
            <DialogFooter>
              <button
                type="button"
                onClick={() =>
                  safe(
                    commands.dialog(
                      "third_party_notices",
                      context?.pane_handle ?? null,
                    ),
                  )
                }
              >
                Third-Party Notices…
              </button>
              <button type="button" onClick={cancel} autoFocus>
                Close
              </button>
            </DialogFooter>
          </div>
        )}
        {stage === "pond" && (
          <Pond onExit={() => resize(aboutSize.current, "shrinking")} />
        )}
        {sunrise && (
          <>
            <div
              className={styles.sun}
              style={
                {
                  top: sunrise.top + sunrise.size * 0.1,
                  width: sunrise.size * 0.8,
                  height: sunrise.size * 0.8,
                  marginLeft: -sunrise.size * 0.4,
                  "--rise": sunrise.scale,
                } as CSSProperties
              }
            />
            <img
              src={newtArt}
              alt=""
              aria-hidden
              className={styles.perched}
              style={{
                top: sunrise.top,
                width: sunrise.size,
                height: sunrise.size,
                marginLeft: -sunrise.size / 2,
              }}
              onAnimationEnd={() => setSunrise(null)}
            />
          </>
        )}
      </div>
    </DialogShell>
  );
}
