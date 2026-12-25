; What a JavaScript or TypeScript module exports. @exported is a declaration (or its name);
; @exported.name is a local name exported from elsewhere in the file.
(export_statement declaration: (_) @exported)
(export_statement declaration: (_ (variable_declarator) @exported))
(export_statement !source (export_clause (export_specifier name: (identifier) @exported.name)))
(export_statement value: (identifier) @exported.name)
