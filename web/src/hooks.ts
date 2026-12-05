import { useEffect, useState } from "react";

export type ThemeChoice = "system" | "light" | "dark";

const THEME_KEY = "theme";
const THEME_EVENT = "note-taker-theme";
const DARK_QUERY = "(prefers-color-scheme: dark)";

export function getThemeChoice(): ThemeChoice {
  const saved = storage.get(THEME_KEY);
  return saved === "light" || saved === "dark" ? saved : "system";
}

/** Put the choice on <html data-theme> (styles.css reads it); "system" leaves it to the OS. */
export function applyTheme(choice: ThemeChoice) {
  if (choice === "system") delete document.documentElement.dataset.theme;
  else document.documentElement.dataset.theme = choice;
}

/** Save and apply a theme choice (this device only). */
export function setThemeChoice(choice: ThemeChoice) {
  storage.set(THEME_KEY, choice);
  applyTheme(choice);
  window.dispatchEvent(new Event(THEME_EVENT));
}

/** The saved theme choice, updated when it changes. */
export function useThemeChoice(): ThemeChoice {
  const [choice, setChoice] = useState(getThemeChoice);
  useEffect(() => {
    const onChange = () => setChoice(getThemeChoice());
    window.addEventListener(THEME_EVENT, onChange);
    return () => window.removeEventListener(THEME_EVENT, onChange);
  }, []);
  return choice;
}

/** "light" | "dark": the theme choice, or the OS setting (live) for "system". */
export function useColorScheme(): "light" | "dark" {
  const choice = useThemeChoice();
  const osDark = useMediaQuery(DARK_QUERY);
  if (choice !== "system") return choice;
  return osDark ? "dark" : "light";
}

/** Whether a CSS media query matches, updated live. */
export function useMediaQuery(query: string): boolean {
  const [matches, setMatches] = useState(() => window.matchMedia(query).matches);
  useEffect(() => {
    const mql = window.matchMedia(query);
    setMatches(mql.matches);
    const onChange = (e: MediaQueryListEvent) => setMatches(e.matches);
    mql.addEventListener("change", onChange);
    return () => mql.removeEventListener("change", onChange);
  }, [query]);
  return matches;
}

/** Narrow screens (phones, iPad Split View): the sidebar slides over the page. */
export const NARROW_QUERY = "(max-width: 700px)";

/** localStorage that never throws (it can be unavailable). */
export const storage = {
  get(key: string): string | null {
    try {
      return localStorage.getItem(key);
    } catch {
      return null;
    }
  },
  set(key: string, value: string) {
    try {
      localStorage.setItem(key, value);
    } catch {
      /* ignore */
    }
  },
};
