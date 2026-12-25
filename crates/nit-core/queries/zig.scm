;; What a Zig file declares: its functions, the types its constants hold, its constants and
;; variables outside any function, and its tests. A declaration's name is the first child of
;; `variable_declaration`; what kind it is comes from its value.

; Functions in a struct, union, enum or opaque type are its methods.
(struct_declaration (function_declaration name: (identifier) @name) @definition.method)
(union_declaration (function_declaration name: (identifier) @name) @definition.method)
(enum_declaration (function_declaration name: (identifier) @name) @definition.method)
(opaque_declaration (function_declaration name: (identifier) @name) @definition.method)

(function_declaration name: (identifier) @name) @definition.function

(variable_declaration . (identifier) @name
  [(struct_declaration) (union_declaration) (opaque_declaration)]) @definition.class

(variable_declaration . (identifier) @name (enum_declaration)) @definition.enum

(variable_declaration . (identifier) @name (error_set_declaration)) @definition.type

; Constants and variables of a file or a type; a function's own are its locals.
(source_file (variable_declaration . (identifier) @name) @definition.constant)
(struct_declaration (variable_declaration . (identifier) @name) @definition.constant)
(union_declaration (variable_declaration . (identifier) @name) @definition.constant)
(enum_declaration (variable_declaration . (identifier) @name) @definition.constant)
(opaque_declaration (variable_declaration . (identifier) @name) @definition.constant)

(source_file (variable_declaration "var" . (identifier) @name) @definition.variable)

(test_declaration (string (string_content) @name)) @definition.test
(test_declaration (identifier) @name) @definition.test
