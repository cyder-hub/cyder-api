SELECT jsonb_build_object(
 'columns', (SELECT jsonb_agg(jsonb_build_object('table',c.relname,'name',a.attname,
    'position',a.attnum,'type',format_type(a.atttypid,a.atttypmod),'not_null',a.attnotnull,
    'default',pg_get_expr(d.adbin,d.adrelid),'collation',coll.collname) ORDER BY c.relname,a.attnum)
   FROM pg_class c JOIN pg_attribute a ON a.attrelid=c.oid AND a.attnum>0 AND NOT a.attisdropped
   LEFT JOIN pg_attrdef d ON d.adrelid=c.oid AND d.adnum=a.attnum
   LEFT JOIN pg_collation coll ON coll.oid=a.attcollation
   WHERE c.relnamespace='public'::regnamespace AND c.relkind='r' AND c.relname<>'__diesel_schema_migrations'),
 'constraints', (SELECT jsonb_agg(jsonb_build_object('table',c.relname,'name',k.conname,
    'type',k.contype,'definition',pg_get_constraintdef(k.oid),'deferred',k.condeferred,
    'deferrable',k.condeferrable,'validated',k.convalidated) ORDER BY c.relname,k.conname)
   FROM pg_constraint k JOIN pg_class c ON c.oid=k.conrelid WHERE c.relnamespace='public'::regnamespace AND c.relname<>'__diesel_schema_migrations'),
 'indexes', (SELECT jsonb_agg(jsonb_build_object('table',tablename,'name',indexname,'definition',indexdef) ORDER BY tablename,indexname)
   FROM pg_indexes WHERE schemaname='public' AND tablename<>'__diesel_schema_migrations'),
 'triggers', (SELECT jsonb_agg(jsonb_build_object('table',c.relname,'name',t.tgname,'definition',pg_get_triggerdef(t.oid),'enabled',t.tgenabled) ORDER BY c.relname,t.tgname)
   FROM pg_trigger t JOIN pg_class c ON c.oid=t.tgrelid WHERE c.relnamespace='public'::regnamespace AND NOT t.tgisinternal AND c.relname<>'__diesel_schema_migrations'),
 'functions', (SELECT jsonb_agg(jsonb_build_object('name',p.proname,'definition',pg_get_functiondef(p.oid)) ORDER BY p.proname)
   FROM pg_proc p WHERE p.pronamespace='public'::regnamespace)
)::text AS value;
