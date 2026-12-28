-- Single addresses in a group, next to its whole accounts:
-- [{"account_id": uuid, "address": lower case}].
ALTER TABLE account_groups ADD COLUMN addresses jsonb NOT NULL DEFAULT '[]';

-- Per account of a group with single addresses: those that are `picked` and
-- the account's `others`. `main`: its main address is picked. Rows are the
-- user's only, as in `account_groups`.
CREATE VIEW group_addresses WITH (security_invoker = true) AS
    SELECT g.id AS group_id, a.id AS account_id,
           array_agg(o.email) FILTER (WHERE p.address IS NOT NULL) AS picked,
           coalesce(array_agg(o.email) FILTER (WHERE p.address IS NULL), '{}') AS others,
           bool_or(p.address IS NOT NULL AND o.email = lower(a.email)) AS main
    FROM account_groups g
    JOIN accounts a ON a.id IN (SELECT (e->>'account_id')::uuid FROM jsonb_array_elements(g.addresses) e)
    JOIN own_addresses o ON o.account_id = a.id
    LEFT JOIN LATERAL (SELECT e->>'address' AS address FROM jsonb_array_elements(g.addresses) e
                       WHERE (e->>'account_id')::uuid = a.id AND e->>'address' = o.email LIMIT 1) p ON true
    GROUP BY g.id, a.id
    HAVING count(p.address) > 0;

-- Whether a message was sent from or to one of `picked`; `me+shop@` is
-- `me@`. With `main`, also one that names none of the account's addresses:
-- from a list, or Bcc. In plpgsql since it runs for many messages.
CREATE FUNCTION mm_names(picked text[], others text[], main boolean, from_addr text, rcpt text[]) RETURNS boolean
LANGUAGE plpgsql IMMUTABLE PARALLEL SAFE AS
$$
DECLARE
    named text[] := array_prepend(lower(from_addr), rcpt);
BEGIN
    IF named && picked THEN
        RETURN true;
    END IF;
    IF NOT main AND array_to_string(named, ' ') NOT LIKE '%+%' THEN
        RETURN false;
    END IF;
    named := ARRAY(SELECT CASE WHEN a LIKE '%+%' AND a <> ALL (others) THEN regexp_replace(a, '^([^+@]+)\+[^@]*@', '\1@') ELSE a END
                   FROM unnest(named) AS u(a));
    RETURN named && picked OR (main AND NOT named && others);
END
$$;

-- Which of an account's addresses (`own`, the main one first) a message is
-- for or from, the recipients first; the main one when it names none.
CREATE FUNCTION mm_own(own text[], from_addr text, rcpt text[]) RETURNS text[]
LANGUAGE plpgsql IMMUTABLE PARALLEL SAFE AS
$$
DECLARE
    named text[];
BEGIN
    IF cardinality(own) < 2 THEN
        RETURN own;
    END IF;
    named := ARRAY(SELECT CASE WHEN a LIKE '%+%' AND a <> ALL (own) THEN regexp_replace(a, '^([^+@]+)\+[^@]*@', '\1@') ELSE a END
                   FROM unnest(rcpt || lower(from_addr)) WITH ORDINALITY AS u(a, n) ORDER BY n);
    named := ARRAY(SELECT o FROM unnest(own) AS u(o) WHERE o = ANY (named) ORDER BY array_position(named, o));
    RETURN CASE WHEN cardinality(named) = 0 THEN own[1:1] ELSE named END;
END
$$;
