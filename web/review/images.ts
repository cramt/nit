import type { FileDiffMetadata } from "@pierre/diffs";

/** The images shown as pictures, not as a "binary files differ" diff (cli.ts serves the same list). */
const IMAGE = /\.(png|jpe?g|gif|webp|avif|bmp|ico|svg)$/i;
export const isImage = (name: string) => IMAGE.test(name);
/** A changed picture with a before and an after, which a pixel diff can compare. */
export const hasPixelDiff = (file: FileDiffMetadata | null | undefined) =>
  !!file && isImage(file.name) && file.type !== "new" && file.type !== "deleted";
