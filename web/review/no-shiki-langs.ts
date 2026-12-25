/**
 * Stands in for `shiki/langs` in the build (vite.config.ts). nit highlights with Pierre's
 * Highlights engine, which carries its own 245 languages; Shiki's 240 grammar files were only
 * a fallback for browsers without WebAssembly SIMD, which now show plain text.
 */
export const bundledLanguages = {};
export const bundledLanguagesInfo = [];
export const bundledLanguagesBase = {};
export const bundledLanguagesAlias = {};
