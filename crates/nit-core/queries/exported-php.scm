; PHP: functions and types are public; a member is public unless marked private or protected.
[(function_definition) (class_declaration) (interface_declaration) (trait_declaration) (enum_declaration)] @exported
([(method_declaration) (property_declaration) (const_declaration)] @exported
  (#not-match? @exported "^((abstract|final|static|readonly)\\s+)*(private|protected)\\b"))
