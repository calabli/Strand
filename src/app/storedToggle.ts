// An on/off choice remembered on this machine (a panel shown or hidden); on until it's turned off.

import { useState } from "react";

export function useStoredToggle(key: string): [boolean, () => void] {
  const [on, setOn] = useState(() => {
    try {
      return localStorage.getItem(key) !== "0";
    } catch {
      return true;
    }
  });
  const toggle = () =>
    setOn((o) => {
      try {
        localStorage.setItem(key, o ? "0" : "1");
      } catch {
        /* Only for this session */
      }
      return !o;
    });
  return [on, toggle];
}
