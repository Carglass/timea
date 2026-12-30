/** Google Calendar's calendar color palette, in its own order. */
export const PROJECT_COLORS = [
  { name: "Radicchio", hex: "#ad1457" },
  { name: "Cherry Blossom", hex: "#d81b60" },
  { name: "Tomato", hex: "#d50000" },
  { name: "Flamingo", hex: "#e67c73" },
  { name: "Tangerine", hex: "#f4511e" },
  { name: "Pumpkin", hex: "#ef6c00" },
  { name: "Mango", hex: "#f09300" },
  { name: "Banana", hex: "#f6bf26" },
  { name: "Citron", hex: "#e4c441" },
  { name: "Avocado", hex: "#c0ca33" },
  { name: "Pistachio", hex: "#7cb342" },
  { name: "Sage", hex: "#33b679" },
  { name: "Basil", hex: "#0b8043" },
  { name: "Eucalyptus", hex: "#009688" },
  { name: "Peacock", hex: "#039be5" },
  { name: "Cobalt", hex: "#4285f4" },
  { name: "Blueberry", hex: "#3f51b5" },
  { name: "Lavender", hex: "#7986cb" },
  { name: "Wisteria", hex: "#b39ddb" },
  { name: "Grape", hex: "#8e24aa" },
  { name: "Amethyst", hex: "#9e69af" },
  { name: "Graphite", hex: "#616161" },
  { name: "Birch", hex: "#a79b8e" },
  { name: "Cocoa", hex: "#795548" },
] as const;

export const DEFAULT_NEW_PROJECT_COLOR = "#039be5";

/** Suggest a color for the next project: a few steps on, so neighbors look distinct. */
export function nextProjectColor(hex: string): string {
  const idx = PROJECT_COLORS.findIndex((c) => c.hex === hex);
  return PROJECT_COLORS[(idx + 5) % PROJECT_COLORS.length].hex;
}
