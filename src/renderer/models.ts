export const sides = ["top", "bottom", "left", "right"] as const;
export type Side = typeof sides[number];
