-- PC Markdown template registry: first approved strong-template set.
-- Business process remains intentionally untemplated in this phase.
UPDATE pc.object_type
   SET doc_template_key = CASE type_key
       WHEN 'product_profile' THEN 'product-profile'
       WHEN 'product_vision' THEN 'product-vision'
       WHEN 'business_rule' THEN 'business-rule'
       WHEN 'product_decision' THEN 'product-decision'
       ELSE doc_template_key
   END
 WHERE type_key IN (
       'product_profile',
       'product_vision',
       'business_rule',
       'product_decision'
   );

DO $$
DECLARE configured_count integer;
BEGIN
    SELECT count(*) INTO configured_count
      FROM pc.object_type
     WHERE (type_key, doc_template_key) IN (
         ('product_profile', 'product-profile'),
         ('product_vision', 'product-vision'),
         ('business_rule', 'business-rule'),
         ('product_decision', 'product-decision')
     );
    IF configured_count <> 4 THEN
        RAISE EXCEPTION 'expected four PC Markdown templates to be registered, found %', configured_count;
    END IF;
END $$;
