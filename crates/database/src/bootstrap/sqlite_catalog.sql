SELECT type AS kind, name,
       CASE WHEN sql IS NULL THEN '' ELSE sql END AS definition
FROM main.sqlite_master
WHERE name NOT GLOB 'sqlite_*'
ORDER BY type COLLATE BINARY, name COLLATE BINARY
LIMIT 2049;
