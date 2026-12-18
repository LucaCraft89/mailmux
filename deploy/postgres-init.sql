-- Runs once as the Postgres superuser when the database volume is created.
-- The application role must NOT be a superuser: superusers bypass row-level security.
CREATE EXTENSION IF NOT EXISTS vector;
CREATE EXTENSION IF NOT EXISTS unaccent;
CREATE EXTENSION IF NOT EXISTS pg_trgm;
DO $$ BEGIN
  IF NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'mailmux') THEN
    CREATE ROLE mailmux LOGIN PASSWORD 'change-me';
  END IF;
END $$;
ALTER DATABASE mailmux OWNER TO mailmux;
GRANT ALL ON SCHEMA public TO mailmux;
