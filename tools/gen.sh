#!/bin/sh
# Пересоздать schema/generated.txt. $1 — папка с wbDefinitionsTES5.pas (tes5.pas) и wbDefinitionsCommon.pas
cd "$(dirname "$0")" && python3 xedit2schema.py "$1/tes5.pas" "$1/wbDefinitionsCommon.pas" ../crates/fk-core/schema/skyrimse.txt > /tmp/fk_generated.txt && mv /tmp/fk_generated.txt ../crates/fk-core/schema/generated.txt
