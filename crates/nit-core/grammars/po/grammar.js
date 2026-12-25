/**
 * gettext PO catalogs, read for their entries: a message is its context, its id and its
 * translations. Comments are kept as nodes of their own; the lines of comment right above a
 * message belong to it, which is for the reader of the tree to say.
 *
 * The parser in src/ is generated: after changing this file, run
 *   tree-sitter generate --abi 14
 * here (tree-sitter 0.25 or later) and commit what it writes.
 */
export default grammar({
  name: "po",

  extras: () => [/\s/],

  rules: {
    catalog: ($) => repeat(choice($.message, $.comment)),

    // "#" and what kind it is (#. extracted, #: reference, #, flags, #| previous, #~ obsolete)
    // are all one line of comment here.
    comment: () => token(seq("#", /[^\n]*/)),

    message: ($) =>
      seq(
        optional(field("context", $.context)),
        field("id", $.id),
        optional(field("plural", $.plural)),
        repeat1($.translation),
      ),

    context: ($) => seq("msgctxt", $.text),
    id: ($) => seq("msgid", $.text),
    plural: ($) => seq("msgid_plural", $.text),
    translation: ($) => seq("msgstr", optional($.index), $.text),
    index: () => seq("[", /\d+/, "]"),

    // One string, or several on following lines that read as one.
    text: ($) => repeat1($.string),
    string: () => token(seq('"', repeat(choice(/[^"\\\n]/, /\\./)), '"')),
  },
});
