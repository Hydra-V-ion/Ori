// Mascotte Ori : SVG construit à partir de src/mascot/ori.json (forme et yeux).
import ori from "./ori.json";

export type MascotState = "idle" | "listening" | "thinking" | "speaking" | "happy" | "error";

export interface Mascot {
  setState(state: MascotState): void;
  setBodyColor(hex: string): void;
}

/** Couleur du corps par niveau de routage, couleur du modèle vision, couleur par défaut. */
export const TIER_COLORS = { fast: "#10B981", medium: "#3B82F6", complex: "#F59E0B" } as const;
export const VISION_COLOR = "#8B5CF6";
export const DEFAULT_COLOR = "#10B981";

const NS = "http://www.w3.org/2000/svg";
const BLINK_MS = 140;

function make(tag: string, attrs: Record<string, string | number>, children: Element[] = []): SVGElement {
  const node = document.createElementNS(NS, tag);
  for (const [k, v] of Object.entries(attrs)) node.setAttribute(k, String(v));
  node.append(...children);
  return node as SVGElement;
}

function scheduleBlink(svg: SVGSVGElement): void {
  window.setTimeout(() => blink(svg), 2500 + Math.random() * 2500);
}

function blink(svg: SVGSVGElement): void {
  svg.dataset.blink = "1";
  window.setTimeout(() => {
    delete svg.dataset.blink;
    scheduleBlink(svg);
  }, BLINK_MS);
}

export function mountMascot(host: HTMLElement): Mascot {
  const { x, y, spacing, scale } = ori.eyes;
  const rx = 5 * scale;
  const ry = 7 * scale;
  const eyeXs = [x - spacing / 2, x + spacing / 2];

  // Chaque œil : ellipse ouverte + arc « content » (∩) + arc « triste » (∪). Le CSS choisit lequel montrer.
  const eyes = eyeXs.map((cx) =>
    make("g", { class: "ori-eye" }, [
      make("ellipse", { class: "ori-open", cx, cy: y, rx, ry }),
      make("path", {
        class: "ori-arc ori-arc-happy",
        d: `M${cx - rx} ${y + 2} Q${cx} ${y - ry * 1.1} ${cx + rx} ${y + 2}`,
      }),
      make("path", {
        class: "ori-arc ori-arc-sad",
        d: `M${cx - rx} ${y - 2} Q${cx} ${y + ry * 0.9} ${cx + rx} ${y - 2}`,
      }),
    ]),
  );

  const look = make("g", { class: "ori-look" }, eyes);
  const body = make("g", { class: "ori-body" }, [
    make("path", { class: "ori-shape", d: ori.body.path }),
    look,
  ]);

  const svg = document.createElementNS(NS, "svg") as SVGSVGElement;
  svg.setAttribute("viewBox", "0 0 100 100");
  svg.setAttribute("class", "ori-svg");
  svg.setAttribute("aria-hidden", "true");
  svg.dataset.state = "idle";
  svg.style.setProperty("--body-fill", DEFAULT_COLOR);
  svg.append(body);
  host.replaceChildren(svg);

  // Les yeux suivent le curseur, amplitude plafonnée à 2,5 unités.
  window.addEventListener("pointermove", (e) => {
    const r = svg.getBoundingClientRect();
    const dx = e.clientX - (r.left + r.width / 2);
    const dy = e.clientY - (r.top + r.height / 2);
    const k = 2.5 / Math.max(120, Math.hypot(dx, dy));
    svg.style.setProperty("--lx", `${(dx * k).toFixed(2)}px`);
    svg.style.setProperty("--ly", `${(dy * k).toFixed(2)}px`);
  });

  scheduleBlink(svg);

  return {
    setState(state: MascotState): void {
      svg.dataset.state = state;
    },
    setBodyColor(hex: string): void {
      svg.style.setProperty("--body-fill", hex);
    },
  };
}
