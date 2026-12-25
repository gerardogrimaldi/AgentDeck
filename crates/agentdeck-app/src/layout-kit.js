// Small GPUI-style view vocabulary for embedded packages.
globalThis.handlers = [];
const timers = [];
const unsupported = new Set();
const cx = {notify(){}, stop_propagation(){}, spawn(){}, timer:{every(ms, f){
    if(timers.length<16) timers.push({ms,f,next:Date.now()+ms});
}}};
let initialized = false;
globalThis.store = new Map();
globalThis.picture = path => new Element("image").source(path);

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
    source(path) { this.node.source=path; return this; }
    w(w) { this.node.width=w; return this; }
    h(h) { this.node.height=h; return this; }
    size(s) { return this.w(s).h(s); }
    px(x) { return this.pl(x).pr(x); }
    pl(x) { this.node.left=x; return this; }
    pr(x) { this.node.right=x; return this; }
    pb(x) { this.node.bottom=x; return this; }
    hover(f) { this.node.hover=f(new Element()).node.background; return this; }
    on_mouse_down(key, f) { if(key==="left") this.down=f; return this; }
    on_mouse_up(key, f) {
        if(key==="left" && this.down) this.on_click((e,c)=>{this.down(e,c);f(e,c)});
        return this;
    }
    justify_center() { this.node.center=true; return this; }
    justify_between() { this.node.between=true; return this; }
    flex() { this.node.type="row"; return this; }
    min_w(x) { this.node.minWidth=x; return this; }
    min_h(y) { this.node.minHeight=y; return this; }
    size_full() { this.node.full=true; return this; }
    flex_1() { this.node.grow=true; return this; }
    flex_initial() { this.node.grow=false; this.node.shrink=true; return this; }
    flex_none() { this.node.grow=false; this.node.shrink=false; return this; }
    tooltip(text) { this.node.tooltip=String(text); return this; }
    truncate() { this.node.truncate=true; return this; }
    font_bold() { this.node.bold=true; return this; }
    max_w(w) { this.node.maxWidth=w; return this; }
    flex_row() { this.node.type = "row"; return this; }
    flex_col() { this.node.type = "column"; return this; }
    items_center() { this.node.alignCenter=true; return this; }
    cursor_pointer() { this.node.pointer=true; return this; }
    on_click(f) { this.node.click = handlers.push(f)-1; return this; }
}
for(const name of "relative overflow_y_scrollbar mode track_scroll on_size_change on_mouse_move".split(" "))
    Element.prototype[name]=function(){unsupported.add(name);return this};
globalThis.element = type => new Element(type);
globalThis.renderComponent = function(json, click) {
    snapshot = JSON.parse(json);
    action = null;
    if(!initialized){ component.init?.(snapshot.props ?? {},cx); initialized=true; }
    for(const t of timers) if(Date.now()>=t.next){t.next=Date.now()+t.ms;t.f(cx);}
    if (click >= 0) handlers[click]?.({},cx);
    const command = action;
    handlers = [];
    const root = component.render(cx);
    const result = JSON.stringify({tree: root?.node ?? root, command, unsupported:[...unsupported]});
    if (result.length > 65536) throw Error("Component too large");
    return result;
};
