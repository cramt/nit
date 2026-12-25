; Go exports what starts with a capital letter.
([(identifier) (type_identifier) (field_identifier)] @exported
  (#match? @exported "^[A-Z]"))
