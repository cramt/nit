import { createHash } from "node:crypto";
import { BRAND } from "@/frame/links";
import icon from "@/assets/icon.svg?inline";
import screenshot from "@/assets/og-shot.jpg?inline";

// The card a link to nit's page shows: nit's icon and name, and nit itself running off the right edge.
export const CARD = {
	site: "nit.sidwebworks.com",
	title: "nit",
	subtitle: "Code review for power users",
	footer: BRAND,
	product: { icon, screenshot, width: 1520, height: 950 },
};

// X and others keep a card's image by its address for days, so the address changes with the card.
export const CARD_VERSION = createHash("sha256").update(JSON.stringify(CARD)).digest("hex").slice(0, 10);
