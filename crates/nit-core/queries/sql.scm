;; What a migration or schema file declares. The grammar reads PostgreSQL's CREATE statements
;; well and loses its way inside some PL/pgSQL bodies; a statement it cannot read is skipped.

(create_table (object_reference name: (identifier) @name)) @definition.table

(create_view (object_reference name: (identifier) @name)) @definition.view

(create_materialized_view (object_reference name: (identifier) @name)) @definition.view

(create_function (object_reference name: (identifier) @name)) @definition.function

(create_type (object_reference name: (identifier) @name)) @definition.type

(create_trigger (object_reference name: (identifier) @name)) @definition.trigger

(create_policy (object_reference name: (identifier) @name)) @definition.policy

(create_index column: (_) @name) @definition.index
