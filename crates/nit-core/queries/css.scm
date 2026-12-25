;; A stylesheet's rules by their selectors, its animations, and the custom properties it sets.

(rule_set (selectors) @name) @definition.rule

(keyframes_statement (keyframes_name) @name) @definition.keyframes

((declaration (property_name) @name) @definition.variable
  (#match? @name "^--"))
