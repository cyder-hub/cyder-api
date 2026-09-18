WITH namespace AS (
    SELECT oid, pg_catalog.quote_ident(nspname) || '.' AS prefix
    FROM pg_catalog.pg_namespace WHERE nspname = pg_catalog.current_schema()
), objects AS (
    SELECT 'relation'::text AS kind, c.relname::text AS name,
        pg_catalog.jsonb_build_object(
            'kind', c.relkind, 'persistence', c.relpersistence,
            'access_method', am.amname, 'options', c.reloptions,
            'rls', c.relrowsecurity, 'force_rls', c.relforcerowsecurity,
            'partition_key', pg_catalog.pg_get_partkeydef(c.oid),
            'partition_bound', pg_catalog.pg_get_expr(c.relpartbound, c.oid, true),
            'columns', (SELECT pg_catalog.jsonb_agg(pg_catalog.jsonb_build_object(
                'name', a.attname, 'type', pg_catalog.format_type(a.atttypid, a.atttypmod),
                'not_null', a.attnotnull, 'identity', a.attidentity,
                'generated', a.attgenerated,
                'collation', (SELECT s.nspname::text || '.' || x.collname::text
                    FROM pg_catalog.pg_collation AS x
                    JOIN pg_catalog.pg_namespace AS s ON s.oid=x.collnamespace
                    WHERE x.oid=a.attcollation),
                'default', pg_catalog.replace(pg_catalog.pg_get_expr(d.adbin, d.adrelid), n.prefix, '@schema.')
            ) ORDER BY a.attnum)
            FROM pg_catalog.pg_attribute AS a
            LEFT JOIN pg_catalog.pg_attrdef AS d ON d.adrelid=a.attrelid AND d.adnum=a.attnum
            WHERE a.attrelid=c.oid AND a.attnum > 0 AND NOT a.attisdropped)
        )::text AS definition
    FROM pg_catalog.pg_class AS c JOIN namespace AS n ON n.oid=c.relnamespace
    LEFT JOIN pg_catalog.pg_am AS am ON am.oid=c.relam
    WHERE c.relkind IN ('r', 'p', 'v', 'm', 'S', 'f', 'c')
    UNION ALL
    SELECT 'constraint', c.relname::text || '/' || k.conname::text,
        pg_catalog.jsonb_build_object(
            'definition', pg_catalog.replace(pg_catalog.pg_get_constraintdef(k.oid, true), n.prefix, '@schema.'),
            'validated', k.convalidated, 'deferrable', k.condeferrable,
            'initially_deferred', k.condeferred
        )::text
    FROM pg_catalog.pg_constraint AS k
    JOIN pg_catalog.pg_class AS c ON c.oid=k.conrelid
    JOIN namespace AS n ON n.oid=c.relnamespace
    UNION ALL
    SELECT 'index', c.relname::text,
        pg_catalog.jsonb_build_object(
            'definition', pg_catalog.replace(pg_catalog.pg_get_indexdef(c.oid), n.prefix, '@schema.'),
            'valid', i.indisvalid, 'ready', i.indisready,
            'live', i.indislive, 'replica_identity', i.indisreplident
        )::text
    FROM pg_catalog.pg_index AS i
    JOIN pg_catalog.pg_class AS c ON c.oid=i.indexrelid
    JOIN namespace AS n ON n.oid=c.relnamespace
    UNION ALL
    SELECT 'trigger', c.relname::text || '/' || t.tgname::text,
        pg_catalog.jsonb_build_object(
            'definition', pg_catalog.replace(pg_catalog.pg_get_triggerdef(t.oid, true), n.prefix, '@schema.'),
            'enabled', t.tgenabled
        )::text
    FROM pg_catalog.pg_trigger AS t
    JOIN pg_catalog.pg_class AS c ON c.oid=t.tgrelid
    JOIN namespace AS n ON n.oid=c.relnamespace
    WHERE NOT t.tgisinternal
    UNION ALL
    SELECT 'internal_trigger', c.relname::text || '/' || k.conname::text || '/' ||
        t.tgtype::text || '/' || p.proname::text,
        pg_catalog.jsonb_build_object('enabled', t.tgenabled, 'deferrable', t.tgdeferrable,
            'initially_deferred', t.tginitdeferred, 'arguments', pg_catalog.encode(t.tgargs, 'hex'))::text
    FROM pg_catalog.pg_trigger AS t
    JOIN pg_catalog.pg_class AS c ON c.oid=t.tgrelid
    JOIN namespace AS n ON n.oid=c.relnamespace
    JOIN pg_catalog.pg_constraint AS k ON k.oid=t.tgconstraint
    JOIN pg_catalog.pg_proc AS p ON p.oid=t.tgfoid
    WHERE t.tgisinternal
    UNION ALL
    SELECT 'function', p.proname::text || '(' || pg_catalog.pg_get_function_identity_arguments(p.oid) || ')',
        pg_catalog.jsonb_build_object(
            'kind', p.prokind, 'source', p.prosrc, 'binary', p.probin,
            'language', l.lanname, 'return_type', p.prorettype::regtype::text,
            'arguments', pg_catalog.pg_get_function_arguments(p.oid),
            'security_definer', p.prosecdef, 'volatility', p.provolatile,
            'strict', p.proisstrict, 'parallel', p.proparallel, 'config', p.proconfig
        )::text
    FROM pg_catalog.pg_proc AS p JOIN namespace AS n ON n.oid=p.pronamespace
    JOIN pg_catalog.pg_language AS l ON l.oid=p.prolang
    UNION ALL
    SELECT 'policy', c.relname::text || '/' || p.polname::text,
        pg_catalog.jsonb_build_object('command', p.polcmd, 'permissive', p.polpermissive,
            'using', pg_catalog.replace(pg_catalog.pg_get_expr(p.polqual, p.polrelid), n.prefix, '@schema.'),
            'check', pg_catalog.replace(pg_catalog.pg_get_expr(p.polwithcheck, p.polrelid), n.prefix, '@schema.'))::text
    FROM pg_catalog.pg_policy AS p JOIN pg_catalog.pg_class AS c ON c.oid=p.polrelid
    JOIN namespace AS n ON n.oid=c.relnamespace
    UNION ALL
    SELECT 'rule', c.relname::text || '/' || r.rulename::text,
        pg_catalog.replace(pg_catalog.pg_get_ruledef(r.oid, true), n.prefix, '@schema.')
    FROM pg_catalog.pg_rewrite AS r JOIN pg_catalog.pg_class AS c ON c.oid=r.ev_class
    JOIN namespace AS n ON n.oid=c.relnamespace
    UNION ALL
    SELECT 'type', t.typname::text,
        pg_catalog.jsonb_build_object('kind', t.typtype, 'category', t.typcategory,
            'base', t.typbasetype::regtype::text, 'not_null', t.typnotnull)::text
    FROM pg_catalog.pg_type AS t JOIN namespace AS n ON n.oid=t.typnamespace
    WHERE t.typrelid=0 AND t.typcategory <> 'A'
)
SELECT kind, name, definition FROM objects
ORDER BY kind COLLATE "C", name COLLATE "C"
LIMIT 2049;
