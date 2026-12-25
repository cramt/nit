import { onDom } from "../base/event";
import { Disposable } from "../base/lifecycle";
import type { At } from "./api";
import type { IHoverService } from "./hoverService";
import { createServiceId } from "./instantiation";

/** ⌘ (Ctrl elsewhere) held over a word underlines it, like an editor's go-to-definition link. */
export const isLinkModifier = (event: MouseEvent | KeyboardEvent) => event.metaKey || event.ctrlKey;

/**
 * The underline follows the key as well as the pointer: pressing ⌘ over a word underlines it at
 * once, and letting go removes it. Only identifiers get it (tree-sitter's, per line, asked once),
 * like an editor: keywords, strings, comments and punctuation aren't links. A package's name is
 * one too: it opens the package's card.
 */
export interface ITokenLinkService {
  /** The pointer is on a word; it also asks the hover service for the word's card. */
  enterToken(element: Element, event: PointerEvent, at: At, col: number): void;
  leaveToken(element: Element): void;
  /** ⌘-click goes to a definition only from an identifier. */
  isIdentifierAt(at: At, col: number): Promise<boolean>;
}

export const ITokenLinkService = createServiceId<ITokenLinkService>("tokenLinkService");

const LINK_ATTRIBUTE = "data-nit-link";

type HoveredToken = { element: Element; at: At; col: number };

export class TokenLinkService extends Disposable implements ITokenLinkService {
  private _hoveredToken: HoveredToken | null = null;
  private _isModifierHeld = false;

  /**
   * `findIdentifiers` lists the identifiers on a line; `isPackageAt` says whether the word names
   * a package; `target` is where the modifier key is heard (the window).
   */
  constructor(
    private readonly _hover: IHoverService,
    private readonly _findIdentifiers: (at: At) => Promise<{ name: string; col: number }[]>,
    private readonly _isPackageAt: (element: Element, path: string, col: number) => boolean,
    target: EventTarget = window,
  ) {
    super();
    const followModifier = (event: KeyboardEvent) => {
      if (isLinkModifier(event) === this._isModifierHeld) return;
      this._isModifierHeld = isLinkModifier(event);
      void this._paintLink();
    };
    this._register(onDom(target, "keydown", followModifier as (event: globalThis.Event) => void));
    this._register(onDom(target, "keyup", followModifier as (event: globalThis.Event) => void));
    this._register(
      onDom(target, "blur", () => {
        this._isModifierHeld = false;
        void this._paintLink();
      }),
    );
  }

  enterToken(element: Element, event: PointerEvent, at: At, col: number) {
    this._hoveredToken?.element.removeAttribute(LINK_ATTRIBUTE);
    this._hoveredToken = { element, at, col };
    this._isModifierHeld = isLinkModifier(event);
    void this._paintLink();
    this._hover.enterWord(element, at, col);
  }

  leaveToken(element: Element) {
    element.removeAttribute(LINK_ATTRIBUTE);
    if (this._hoveredToken?.element === element) this._hoveredToken = null;
    this._hover.leaveWord(element);
  }

  async isIdentifierAt(at: At, col: number) {
    return (await this._findIdentifiers(at)).some((i) => col >= i.col && col < i.col + i.name.length);
  }

  private async _paintLink() {
    const token = this._hoveredToken;
    if (!token) return;
    if (!this._isModifierHeld) return token.element.removeAttribute(LINK_ATTRIBUTE);
    // An identifier goes to its definition; a package's name opens its card.
    const isLink =
      this._isPackageAt(token.element, token.at.path, token.col) || (await this.isIdentifierAt(token.at, token.col));
    if (this._hoveredToken === token && this._isModifierHeld) token.element.toggleAttribute(LINK_ATTRIBUTE, isLink);
  }
}
