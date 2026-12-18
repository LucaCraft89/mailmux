#!/bin/sh
# Runs once, as the Postgres superuser, when the database volume is created.
# The application role must NOT be a superuser: superusers bypass row-level security.
set -eu
pw=$(cat /run/secrets/mailmux_db_password)
psql -v ON_ERROR_STOP=1 -v pw="$pw" --username "$POSTGRES_USER" --dbname "$POSTGRES_DB" <<'SQL'
CREATE EXTENSION IF NOT EXISTS vector;
CREATE EXTENSION IF NOT EXISTS unaccent;
CREATE EXTENSION IF NOT EXISTS pg_trgm;
CREATE ROLE mailmux LOGIN PASSWORD :'pw';
ALTER DATABASE mailmux OWNER TO mailmux;
GRANT ALL ON SCHEMA public TO mailmux;
SQL
