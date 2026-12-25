// Small GPUI-style view vocabulary for embedded packages.
globalThis.handlers = [];
const timers = [];
let sizes = new Map();
let dragSources = new Map();
let dragTargets = new Map();
const unsupported = new Set();
const cx = {notify(){}, stop_propagation(){}, spawn(){}, timer:{every(ms, f){
    if(timers.length<16) timers.push({ms,f,next:Date.now()+ms});
}}};
let initialized = false;
globalThis.store = new Map();
const storage = new Map();
globalThis.localStorage = {getItem:k=>storage.get(k)??null,setItem:(k,v)=>storage.set(k,String(v)),removeItem:k=>storage.delete(k)};
globalThis.overlaySpec = null;
globalThis.makeOverlay = spec => {
    if(spec.mod!==snapshot.module){unsupported.add("external overlay");return;}
    overlaySpec=spec;
};
globalThis.dismissOverlay = ()=>{overlaySpec=null;};
globalThis.pins = new Set();
globalThis.dispatch = (name,args={})=>{
    if(name==="terminal.pin") {if(args.pinned)pins.add(args.terminal);else pins.delete(args.terminal);return;}
    action={name,args};
};

globalThis.picture = path => new Element("image").source(path);

globalThis.snapshot = {};
globalThis.action = null;
class Element {
    constructor(type = "column") { this.node = {type, children: []}; }
    child(v) {
        v?.notifySize?.();
        if (v != null && v !== false) this.node.children.push(v.node ?? v);
        return this;
    }
    notifySize(){
        if(!this.sizeChange)return;
        const size=JSON.stringify(snapshot.window);
        if(sizes.get(this.node.id)!==size){
            sizes.set(this.node.id,size);
            this.sizeChange(snapshot.window,cx);
        }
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
    on_size_change(f){this.sizeChange=f;return this;}
    on_mouse_move(f){this.move=f;return this;}
    on_mouse_up(key, f) {
        if(key==="left" && this.down && this.move){
            this.node.drag=true;
            dragSources.set(this.node.id,this.down);
            dragTargets.set(this.node.id,(e,c)=>{this.move(e,c);f(e,c)});
        }
        if(key==="left" && this.down) this.on_click((e,c)=>{this.down(e,c);f(e,c)});
        return this;
    }
    justify_center() { this.node.center=true; return this; }
    justify_between() { this.node.between=true; return this; }
    relative(){this.node.relative=true;return this;}
    absolute(){this.node.absolute=true;return this;}
    left(x){this.node.x=x;return this;}
    top(y){this.node.y=y;return this;}
    loop(property,options){if(property==="opacity") this.node.fade=options;else unsupported.add("loop:"+property);return this;}
    spin(ms){this.node.spin=ms;return this;}
    pt(v){this.node.padTop=v;return this;}
    mx(v){this.node.mx=v;return this;}
    my(v){this.node.my=v;return this;}
    mt(v){this.node.mt=v;return this;}
    mr(v){this.node.mr=v;return this;}
    border(v){this.node.border=v;return this;}
    border_t(v){this.node.bt=v;return this;}
    border_b(v){this.node.bb=v;return this;}
    border_l(v){this.node.bl=v;return this;}
    border_color(v){this.node.line=v;return this;}
    w_full(){this.node.fullWidth=true;return this;}
    h_full(){this.node.fullHeight=true;return this;}
    font_medium(){this.node.medium=true;return this;}
    font_semibold(){return this.font_bold();}
    justify_end(){this.node.end=true;return this;}
    overflow_y_scrollbar(){this.node.scroll=true;return this;}
    mode(v){this.node.mode=v;return this;}
    track_scroll(handle){this.node.track=handle.index;handle.index=null;return this;}
    on_hover(f){this.node.enter=handlers.push((e,c)=>f(true,c))-1;this.node.leave=handlers.push((e,c)=>f(false,c))-1;return this;}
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
for(const name of "self_start rounded_bl".split(" "))
    Element.prototype[name]=function(){unsupported.add(name);return this};
globalThis.element = type => new Element(type);
globalThis.renderComponent = function(json, click) {
    snapshot = JSON.parse(json);
    action = null;
    for(const p of snapshot.panes??[])p.pinned=pins.has(p.address);
    if(!initialized){ component.init?.(snapshot.props ?? {},cx); initialized=true; }
    for(const t of timers) if(Date.now()>=t.next){t.next=Date.now()+t.ms;t.f(cx);}
    if(snapshot.drag){
        const [from,to]=snapshot.drag;
        const down=dragSources.get(from),up=dragTargets.get(to);
        if(down && up){down({},cx);up({},cx);}
    } else if (click >= 0) handlers[click]?.({},cx);
    const command = action;
    handlers = [];dragSources.clear();dragTargets.clear();
    const root = component.render(cx);
    let popup;
    if(overlaySpec){
        const before=snapshot.props;
        snapshot.props={...overlaySpec.props,overlay:"local"};
        const view=component.render(cx);
        popup={tree:view?.node??view,width:overlaySpec.width,height:overlaySpec.height,close:handlers.push(dismissOverlay)-1};
        snapshot.props=before;
    }
    const result = JSON.stringify({popup,tree: root?.node ?? root, command, unsupported:[...unsupported]});
    if (result.length > 65536) throw Error("Component too large");
    return result;
};
