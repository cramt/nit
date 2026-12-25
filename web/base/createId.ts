import { nanoid } from "nanoid";

/** A new id for something the page makes (a draft): 21 URL-safe characters, as random as a UUID's 122 bits. */
export const createId = () => nanoid();
