/**
 * Whose API key this is, by the prefix the provider gives its keys: Anthropic's start `sk-ant-`,
 * OpenAI's project and service keys `sk-proj-` and `sk-svcacct-`. Anything else (an old OpenAI
 * key, OpenRouter's `sk-or-`) can't be told apart, and is nobody's here.
 */
export function keyOwner(key: string): "anthropic" | "openai" | null {
  const k = key.trim();
  if (k.startsWith("sk-ant-")) return "anthropic";
  if (k.startsWith("sk-proj-") || k.startsWith("sk-svcacct-")) return "openai";
  return null;
}
