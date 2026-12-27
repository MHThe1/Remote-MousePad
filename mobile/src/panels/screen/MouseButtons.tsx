import type { PointerEvent, ReactNode } from "react";
import { ChevronDown, ChevronUp, Disc, MousePointerClick } from "lucide-react";
import { ws } from "../../ws";
import { hapticRightClick, hapticScroll, hapticTap } from "../../haptics";
import { scrollButtonDelta } from "../../lib/scroll";
import type { Button, ScreenController } from "../../lib/screenControl";

/** Presses while held, so another finger on the picture can drag with it. */
function HoldButton({ id, button, control, className = "", label, children }: {
  id: string;
  button: Button;
  control: ScreenController;
  className?: string;
  label: string;
  children: ReactNode;
}) {
  const release = () => control.button(button, false);
  return (
    <button id={id} className={`trigger-btn ${className}`} aria-label={label}
      onPointerDown={(e: PointerEvent<HTMLButtonElement>) => {
        // Capture, so sliding off the button doesn't let go of a drag.
        e.currentTarget.setPointerCapture(e.pointerId);
        if (button === "right") hapticRightClick();
        else hapticTap();
        control.button(button, true);
      }}
      onPointerUp={release} onPointerCancel={release} onLostPointerCapture={release}
      onContextMenu={(e) => e.preventDefault()}>
      {children}
    </button>
  );
}

export default function MouseButtons({ control }: { control: ScreenController }) {
  const scroll = (direction: "up" | "down") => {
    hapticScroll();
    ws.send({ type: "scroll", dx: 0, dy: scrollButtonDelta(direction) });
  };
  return (
    <div className="trigger-buttons" onMouseDown={(e) => e.preventDefault()}>
      <HoldButton id="screen-btn-left-trigger" button="left" control={control} label="Left button">
        <MousePointerClick size={18} />
        <span>Left</span>
      </HoldButton>
      <div className="trigger-middle-group">
        <button id="screen-btn-scroll-up" className="scroll-mini-btn" aria-label="Scroll up" onClick={() => scroll("up")}>
          <ChevronUp size={18} />
        </button>
        <HoldButton id="screen-btn-middle-trigger" button="middle" control={control} className="trigger-middle"
          label="Middle button">
          <Disc size={16} />
        </HoldButton>
        <button id="screen-btn-scroll-down" className="scroll-mini-btn" aria-label="Scroll down" onClick={() => scroll("down")}>
          <ChevronDown size={18} />
        </button>
      </div>
      <HoldButton id="screen-btn-right-trigger" button="right" control={control} label="Right button">
        <MousePointerClick size={18} style={{ transform: "scaleX(-1)" }} />
        <span>Right</span>
      </HoldButton>
    </div>
  );
}
