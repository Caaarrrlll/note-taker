import { useEffect, useMemo, useRef, useState } from "react";
import { createReactBlockSpec } from "@blocknote/react";

import {
  bottomOf,
  COLOR_VALUES as EXPORT_COLORS,
  COLORS,
  DEFAULT_HEIGHT,
  DRAWING_WIDTH,
  eraseAt,
  finishStroke,
  GROW_BY,
  GROW_MARGIN,
  parseStrokes,
  roundPoint,
  SIZES,
  strokePath,
  type Stroke,
  type StrokeColor,
} from "../drawing";

/** "Drawing" block (`/drawing`): handwriting and sketches, stored as strokes in the block. */
export const createDrawingBlock = createReactBlockSpec(
  {
    type: "drawing",
    propSchema: {
      strokes: { default: "[]" },
      height: { default: DEFAULT_HEIGHT },
    },
    content: "none",
  },
  {
    render: ({ block, editor }) => (
      <Drawing
        strokesJson={block.props.strokes}
        height={block.props.height}
        onChange={(strokes, height) => editor.updateBlock(block.id, { props: { strokes, height } })}
      />
    ),
  },
);

/** On screen the default colour follows the theme's text colour. */
const COLOR_VALUES: Record<StrokeColor, string> = { ...EXPORT_COLORS, default: "currentColor" };
const COLOR_NAMES: Record<StrokeColor, string> = {
  default: "Text colour",
  red: "Red",
  blue: "Blue",
  green: "Green",
};
const SIZE_NAMES = ["Thin", "Medium", "Thick"];
/** Eraser reach around the pointer, in drawing units. */
const ERASER_RADIUS = 10;
/** Pen buttons: the eraser end of a Windows pen sets this bit. */
const ERASER_BUTTON = 32;

interface DrawingProps {
  strokesJson: string;
  height: number;
  onChange: (strokesJson: string, height: number) => void;
}

/** What the pointer that is down is doing. */
interface Gesture {
  pointerId: number;
  /** The stroke being drawn, or null while erasing. */
  stroke: Stroke | null;
  /** The strokes left so far while erasing. */
  remaining: Stroke[];
}

function Drawing({ strokesJson, height, onChange }: DrawingProps) {
  const strokes = useMemo(() => parseStrokes(strokesJson), [strokesJson]);
  const [tool, setTool] = useState<"pen" | "eraser">("pen");
  const [color, setColor] = useState<StrokeColor>("default");
  const [size, setSize] = useState<number>(SIZES[1]);
  const [fingerDraws, setFingerDraws] = useState(false);
  // Redraws while a gesture is in progress (the gesture itself lives in a ref).
  const [, setFrame] = useState(0);
  const gesture = useRef<Gesture | null>(null);
  const undoStack = useRef<string[]>([]);
  const redoStack = useRef<string[]>([]);
  const svg = useRef<SVGSVGElement>(null);

  // Safari: a Pencil touch would also scroll the page; fingers still scroll.
  useEffect(() => {
    const el = svg.current;
    if (!el) return;
    const onTouch = (e: TouchEvent) => {
      const stylus = [...e.touches].some((t) => (t as Touch & { touchType?: string }).touchType === "stylus");
      if (stylus) e.preventDefault();
    };
    el.addEventListener("touchstart", onTouch, { passive: false });
    el.addEventListener("touchmove", onTouch, { passive: false });
    return () => {
      el.removeEventListener("touchstart", onTouch);
      el.removeEventListener("touchmove", onTouch);
    };
  }, []);

  const save = (next: Stroke[], nextHeight: number) => {
    undoStack.current.push(strokesJson);
    redoStack.current = [];
    onChange(JSON.stringify(next), nextHeight);
  };
  const undo = () => {
    const previous = undoStack.current.pop();
    if (previous === undefined) return;
    redoStack.current.push(strokesJson);
    onChange(previous, height);
  };
  const redo = () => {
    const next = redoStack.current.pop();
    if (next === undefined) return;
    undoStack.current.push(strokesJson);
    onChange(next, height);
  };

  /** Pointer position in drawing units. */
  const toDrawing = (e: { clientX: number; clientY: number }) => {
    const box = svg.current!.getBoundingClientRect();
    const scale = DRAWING_WIDTH / box.width;
    return { x: (e.clientX - box.left) * scale, y: (e.clientY - box.top) * scale };
  };

  const addPoints = (e: React.PointerEvent) => {
    const g = gesture.current!;
    const events = e.nativeEvent.getCoalescedEvents?.() ?? [];
    for (const ev of events.length ? events : [e.nativeEvent]) {
      const { x, y } = toDrawing(ev);
      if (g.stroke) {
        const pressure = ev.pointerType === "pen" ? ev.pressure || 0.5 : 0.5;
        g.stroke.points.push(...roundPoint(x, y, pressure));
      } else {
        g.remaining = eraseAt(g.remaining, x, y, ERASER_RADIUS);
      }
    }
    setFrame((n) => n + 1);
  };

  const onPointerDown = (e: React.PointerEvent<SVGSVGElement>) => {
    // Fingers scroll the page (and a resting palm draws nothing) unless finger drawing is on.
    if (e.pointerType === "touch" && !fingerDraws) return;
    const eraserEnd = (e.buttons & ERASER_BUTTON) !== 0;
    if (e.button !== 0 && !eraserEnd) return;
    if (gesture.current) return;
    e.preventDefault();
    e.stopPropagation();
    e.currentTarget.setPointerCapture(e.pointerId);
    const erasing = tool === "eraser" || eraserEnd;
    gesture.current = {
      pointerId: e.pointerId,
      stroke: erasing ? null : { color, size, points: [], ...(e.pointerType === "pen" ? {} : { simulated: true }) },
      remaining: strokes,
    };
    addPoints(e);
  };

  const onPointerMove = (e: React.PointerEvent<SVGSVGElement>) => {
    if (gesture.current?.pointerId !== e.pointerId) return;
    e.preventDefault();
    addPoints(e);
  };

  // Up or cancelled (iPadOS may cancel a Pencil stroke): keep what was drawn.
  const onPointerEnd = (e: React.PointerEvent<SVGSVGElement>) => {
    const g = gesture.current;
    if (g?.pointerId !== e.pointerId) return;
    gesture.current = null;
    if (g.stroke) {
      const next = [...strokes, finishStroke(g.stroke)];
      const grow = bottomOf(next) > height - GROW_MARGIN;
      save(next, grow ? height + GROW_BY : height);
    } else if (g.remaining.length !== strokes.length) {
      save(g.remaining, height);
    }
    setFrame((n) => n + 1);
  };

  const g = gesture.current;
  const shown = g && !g.stroke ? g.remaining : strokes;

  return (
    <div className="drawing" contentEditable={false}>
      <div className="drawing-toolbar" role="toolbar" aria-label="Drawing tools">
        <ToolButton label="Pen" pressed={tool === "pen"} onClick={() => setTool("pen")}>
          <PenIcon />
        </ToolButton>
        <ToolButton label="Eraser" pressed={tool === "eraser"} onClick={() => setTool("eraser")}>
          <EraserIcon />
        </ToolButton>
        <span className="drawing-divider" />
        {COLORS.map((c) => (
          <ToolButton
            key={c}
            label={COLOR_NAMES[c]}
            pressed={color === c}
            onClick={() => {
              setColor(c);
              setTool("pen");
            }}
          >
            <span className="drawing-swatch" style={{ background: c === "default" ? "var(--text)" : COLOR_VALUES[c] }} />
          </ToolButton>
        ))}
        <span className="drawing-divider" />
        {SIZES.map((s, i) => (
          <ToolButton
            key={s}
            label={SIZE_NAMES[i]}
            pressed={size === s}
            onClick={() => {
              setSize(s);
              setTool("pen");
            }}
          >
            <span className="drawing-dot" style={{ width: 3 + i * 3, height: 3 + i * 3 }} />
          </ToolButton>
        ))}
        <span className="drawing-divider" />
        <ToolButton label="Undo" onClick={undo}>
          <UndoIcon />
        </ToolButton>
        <ToolButton label="Redo" onClick={redo}>
          <UndoIcon flip />
        </ToolButton>
        <ToolButton label="Draw with finger" pressed={fingerDraws} onClick={() => setFingerDraws((on) => !on)}>
          <HandIcon />
        </ToolButton>
      </div>
      <svg
        ref={svg}
        className={`drawing-canvas${fingerDraws ? " finger" : ""}${tool === "eraser" ? " erasing" : ""}`}
        viewBox={`0 0 ${DRAWING_WIDTH} ${height}`}
        style={{ aspectRatio: `${DRAWING_WIDTH} / ${height}` }}
        role="img"
        aria-label={`Drawing (${strokes.length} strokes)`}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={onPointerEnd}
        onPointerCancel={onPointerEnd}
      >
        {shown.map((s, i) => (
          <path key={i} d={strokePath(s)} fill={COLOR_VALUES[s.color]} />
        ))}
        {g?.stroke && <path d={strokePath(finishStroke(g.stroke))} fill={COLOR_VALUES[g.stroke.color]} />}
      </svg>
    </div>
  );
}

function ToolButton({
  label,
  pressed,
  onClick,
  children,
}: {
  label: string;
  pressed?: boolean;
  onClick: () => void;
  children: React.ReactNode;
}) {
  return (
    <button
      type="button"
      className={`icon-button drawing-tool${pressed ? " active" : ""}`}
      aria-label={label}
      aria-pressed={pressed}
      title={label}
      onClick={onClick}
    >
      {children}
    </button>
  );
}

const iconProps = {
  width: 16,
  height: 16,
  viewBox: "0 0 16 16",
  fill: "none",
  stroke: "currentColor",
  strokeWidth: 1.3,
  strokeLinecap: "round" as const,
  strokeLinejoin: "round" as const,
  "aria-hidden": true,
};

export function PenIcon() {
  return (
    <svg {...iconProps}>
      <path d="M10.5 2.5l3 3-8 8H2.5v-3z" />
      <path d="M9 4l3 3" />
    </svg>
  );
}

function EraserIcon() {
  return (
    <svg {...iconProps}>
      <path d="M6 13.5h7.5M2.8 10.2l6.7-6.7a1.4 1.4 0 012 0l1 1a1.4 1.4 0 010 2L7.2 12.8H5.4z" />
      <path d="M6 6.9l3.1 3.1" />
    </svg>
  );
}

function UndoIcon({ flip }: { flip?: boolean }) {
  return (
    <svg {...iconProps} style={flip ? { transform: "scaleX(-1)" } : undefined}>
      <path d="M5.5 3.5L2.5 6.5l3 3" />
      <path d="M2.5 6.5h7a3.5 3.5 0 010 7H7" />
    </svg>
  );
}

function HandIcon() {
  return (
    <svg {...iconProps}>
      <path d="M5.5 8V3.5a1 1 0 012 0V7.5M7.5 7V2.5a1 1 0 012 0V7.5M9.5 7.5V3.5a1 1 0 012 0v5.5a5 5 0 01-5 5c-1.6 0-2.6-.7-3.5-2L2 9.6a1 1 0 011.6-1.2L5.5 10" />
    </svg>
  );
}
