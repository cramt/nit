; Ruby: methods are public until a bare `private` or `protected` in their class (read in code).
[(method) (singleton_method) (class) (module)] @exported
; A constant is public too, unless private_constant says otherwise (not read).
(assignment left: (constant)) @exported
