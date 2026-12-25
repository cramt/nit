; C and C++: what isn't static has external linkage. Functions are marked on their declarator,
; which is what nit's definitions are.
((function_definition declarator: (function_declarator) @exported) @def
  (#not-match? @def "^static\\b"))
((declaration declarator: (function_declarator) @exported) @def
  (#not-match? @def "^static\\b"))
[(class_specifier) (struct_specifier) (enum_specifier) (union_specifier)] @exported
