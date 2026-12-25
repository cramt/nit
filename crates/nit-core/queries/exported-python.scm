; Python: by convention, a name that starts with an underscore is private to its module.
((identifier) @exported
  (#not-match? @exported "^_"))
