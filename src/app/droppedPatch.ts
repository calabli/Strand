// Dragging a .patch or .diff file into the window. The desktop app reads the dropped file on the Rust side; the browser
// preview reads it here.

import { useEffect, useRef } from "react";
import { inTauri, onPatchDropped } from "../api/commands";

export function useDroppedPatch(on: boolean, drop: (patch: { text: string; name?: string }) => void, failed: (message: string) => void) {
  const ref = useRef({ drop, failed });
  ref.current = { drop, failed };
  useEffect(() => {
    if (!on) return;
    if (inTauri) {
      return onPatchDropped(
        (f) => ref.current.drop(f),
        (msg) => ref.current.failed(msg),
      );
    }
    const isPatch = (n: string) => /\.(patch|diff)$/i.test(n);
    const over = (e: DragEvent) => {
      if (e.dataTransfer?.types.includes("Files")) e.preventDefault();
    };
    const drop = (e: DragEvent) => {
      const f = [...(e.dataTransfer?.files ?? [])].find((x) => isPatch(x.name));
      if (!f) return;
      e.preventDefault();
      f.text().then((text) => ref.current.drop({ text, name: f.name }));
    };
    window.addEventListener("dragover", over);
    window.addEventListener("drop", drop);
    return () => {
      window.removeEventListener("dragover", over);
      window.removeEventListener("drop", drop);
    };
  }, [on]);
}
