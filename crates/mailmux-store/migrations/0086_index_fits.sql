-- A tsvector has room for 1 MB. Mail with more different words than that is
-- found by those at its start, instead of not being stored.
CREATE FUNCTION mm_index(subject text, sender text, files text, body text, parts text) RETURNS tsvector
LANGUAGE plpgsql STABLE AS $$
DECLARE
    n int := 200000;
BEGIN
    LOOP
        BEGIN
            RETURN setweight(to_tsvector('simple', unaccent(left(subject, n))), 'A') ||
                   setweight(to_tsvector('simple', unaccent(left(sender, n))), 'B') ||
                   setweight(to_tsvector('simple', unaccent(left(files, n))), 'C') ||
                   setweight(to_tsvector('simple', unaccent(left(body, n))), 'D') ||
                   strip(to_tsvector('simple', unaccent(left(parts, 4 * n))));
        EXCEPTION WHEN program_limit_exceeded THEN
            n := n / 2;
            IF n < 1000 THEN
                RETURN ''::tsvector;
            END IF;
        END;
    END LOOP;
END
$$;

-- `old` with more words, or as many of them as there is room for.
CREATE FUNCTION mm_index_add(old tsvector, more text, parts text) RETURNS tsvector
LANGUAGE plpgsql STABLE AS $$
DECLARE
    n int := 200000;
BEGIN
    LOOP
        BEGIN
            RETURN coalesce(old, ''::tsvector) ||
                   setweight(to_tsvector('simple', unaccent(left(more, n))), 'D') ||
                   strip(to_tsvector('simple', unaccent(left(parts, 4 * n))));
        EXCEPTION WHEN program_limit_exceeded THEN
            n := n / 2;
            IF n < 1000 THEN
                RETURN old;
            END IF;
        END;
    END LOOP;
END
$$;
