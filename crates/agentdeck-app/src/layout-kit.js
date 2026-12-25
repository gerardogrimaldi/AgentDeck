// Small GPUI-style view vocabulary for embedded packages.
globalThis.handlers = [];
globalThis.snapshot = {};
globalThis.action = null;
class Element {
    constructor(type = "column") { this.node = {type, children: []}; }
    child(v) {
        if (v != null && v !== false) this.node.children.push(v.node ?? v);
        return this;
    }
    children(list) { for (const v of list) this.child(v); return this; }
    when(condition, f) { return condition ? f(this) ?? this : this; }
    id(v) { this.node.id = v; return this; }
    bg(v) { this.node.background = v; return this; }
    text_color(v) { this.node.color = v; return this; }
    text_size(v) { this.node.font = v; return this; }
    gap(v) { this.node.gap = v; return this; }
    p(v) { this.node.padding = v; return this; }
    rounded(v) { this.node.radius = v; return this; }
    flex() { return this; }
    flex_row() { this.node.type = "row"; return this; }
    flex_col() { this.node.type = "column"; return this; }
    items_center() { return this; }
    cursor_pointer() { return this; }
    on_click(f) { this.node.click = handlers.push(f)-1; return this; }
}
globalThis.element = type => new Element(type);
globalThis.renderComponent = function(json, click) {
    snapshot = JSON.parse(json);
    action = null;
    if (click >= 0) handlers[click]?.({});
    const command = action;
    handlers = [];
    const root = component.render({notify() {}});
    const result = JSON.stringify({tree: root?.node ?? root, command});
    if (result.length > 65536) throw Error("Component too large");
    return result;
};
