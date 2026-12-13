-- A portable target can have several item IDs after independent offline edits.
-- Keep the ID already bound here. Never group files or override a manual link.
CREATE TEMP VIEW item_aliases AS
SELECT s.item AS source,b.item AS destination
FROM shared_targets s JOIN bindings b ON b.kind=s.kind AND b.target=s.target
WHERE s.kind IN ('url','draft','app') AND s.item<>b.item
AND NOT EXISTS (SELECT 1 FROM bindings own WHERE own.item=s.item)
AND NOT EXISTS (SELECT 1 FROM shared_targets original
                WHERE original.item=b.item AND original.target<>b.target);

-- Retain the original source so a removal can delete the observed tokens
-- in their original Automerge documents, even across different buckets.
CREATE TEMP VIEW assignments AS
SELECT token,item,tag,item AS source FROM links
WHERE NOT EXISTS (SELECT 1 FROM item_aliases a WHERE a.source=links.item)
UNION ALL
SELECT l.token,a.destination,l.tag,l.item
FROM item_aliases a JOIN links l ON l.item=a.source;
