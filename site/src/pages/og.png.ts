import { ogImage } from "@/og";
import type { APIRoute } from "astro";
import { CARD } from "@/og-card";

export const GET: APIRoute = () => ogImage(CARD);
