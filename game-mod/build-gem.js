rowPanels[build.id] = row;
row.SetAttributeString("tools_id", String(build.id));
row.SetAttributeString("tools_author", String(build.a));
row.SetPanelEvent("oncontextmenu", function () {
    row.AddClass("ToolsContextRow");
    $.DispatchEvent("ClientUI_FireOutput", "crygup_build_menu");
});
if (index === 0) $.DispatchEvent("ClientUI_FireOutput", "crygup_build_rows");
