SELECT json_group_array(json_object('kind',type,'name',name,'table',tbl_name,'sql',sql)) AS value
FROM (SELECT type,name,tbl_name,sql FROM sqlite_schema WHERE name NOT LIKE 'sqlite_%' ORDER BY type,name);
