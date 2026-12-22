# Layout data carries a schema version

The data a layout receives has a schema version, and every layout declares the version it was written for. Adding fields keeps the version; renaming, removing or retyping one raises it. A layout written for another version is refused when uploaded and, after an upgrade, cannot render until it is uploaded again for the current version; built-in layouts always match. Issued documents keep their PDF and the data they were issued with, so they are never rendered again and a schema change cannot alter them.

Amended with ADR 0031: a new field also raises the version when a layout that ignores it would print figures that do not add up or differ from the e-invoice, as the discounts did (schema 2).
