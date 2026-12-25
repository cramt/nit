;; A script's functions, and the variables it sets outside any of them.

(function_definition name: (word) @name) @definition.function

(program (variable_assignment name: (variable_name) @name) @definition.variable)

(program
  (declaration_command (variable_assignment name: (variable_name) @name)) @definition.variable)
