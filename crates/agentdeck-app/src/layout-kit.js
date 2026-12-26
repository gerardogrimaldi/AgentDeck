// Small GPUI-style view vocabulary for embedded packages.
globalThis.handlers = [];
const timers = [];
const inputs=new Map();
let nextInput=0;
globalThis.TextState=class {
    static new(options){return new this(options)}
    constructor(options){this.id=++nextInput;this.text="";this.placeholder=options?.placeholder;this.events={};inputs.set(this.id,this);}
    value(){return this.text}
    set_value(s){this.text=String(typeof s==="object"&&s!==null?s.text??"":s??"")}
    replace(s){this.set_value(s)}
    focus(){} blur(){}
    on(name,callback){this.events[name]=callback}
    release(){inputs.delete(this.id)}
};
globalThis.TextField=class {
    static new(state){const field=element("input");field.node.input=state.id;field.node.value=state.text;field.node.placeholder=state.placeholder;return field;}
};
globalThis.actions=[];
globalThis.changes=new Map();
globalThis.setValue=(k,v)=>{store.set(k,v);changes.set(k,v??null);};
// Host requests answered later: "send" resolves when the person sends or cancels it in
// AgentDeck's review window. Everything else (keys, shell commands) is refused.
let hostSeq=0;
const pendingHost=new Map();
globalThis.requestHost=(args)=>{
    if(args?.[0]==="send"){
        const request=++hostSeq;
        dispatch("compose.preview",{terminal:args[1],text:args[2],request});
        return new Promise(resolve=>pendingHost.set(request,resolve));
    }
    // read-only: the machines AgentDeck knows and whether a session is open on each
    if(args?.[0]==="machine"&&args?.[1]==="ls"){
        const machines=(snapshot.machines??[]).map(m=>({name:m.name,state:m.state??"disconnected"}));
        return Promise.resolve({code:0,stdout:JSON.stringify({machines}),stderr:""});
    }
    return Promise.resolve({code:1,stdout:"",stderr:"No direct command access"});
};

let sizes = new Map();
let dragSources = new Map();
let dragTargets = new Map();
const unsupported = new Set();
// cx.notify() asks for a new render soon (instead of the next twice-a-second refresh)
let dirty = false;
// notify() and setBadge() calls since the last render, for the host
const notices = [];
let noticeCount = 0;
let badge;
const cx = {notify(){dirty=true}, stop_propagation(){}, spawn(f){
    // the host runs queued promise jobs before each render, so async work completes there
    try{Promise.resolve(typeof f==="function"?f(cx):f).catch(()=>{});}catch(e){}
}, timer:{every(ms, f){
    if(timers.length<16) timers.push({ms,f,next:Date.now()+ms});
}}};
globalThis.postNotice = n => {
    const id = "notice-" + (++noticeCount);
    const text = v => String(v ?? "").slice(0, 200);
    if (notices.length < 4)
        notices.push({id, title: text(n?.title), body: text(n?.body), level: String(n?.level ?? "info")});
    return id;
};
globalThis.setBadgeText = v => {badge = {text: v == null ? null : String(v).slice(0, 12)}; return null;};
let initialized = false;
globalThis.store = new Map();
// localStorage: kept by the host per layout and block on this PC, so it survives restarts
const storage = new Map();
let storageDirty = false;
globalThis.localStorage = {
    getItem: k => storage.get(String(k)) ?? null,
    setItem: (k, v) => { k = String(k); v = String(v); if (storage.get(k) !== v) { storage.set(k, v); storageDirty = true; } },
    removeItem: k => { if (storage.delete(String(k))) storageDirty = true; },
    clear: () => { if (storage.size) { storage.clear(); storageDirty = true; } },
    key: i => [...storage.keys()][i] ?? null,
    get length() { return storage.size; },
};
globalThis.loadStorage = json => { for (const [k, v] of Object.entries(JSON.parse(json) ?? {})) storage.set(k, String(v)); };
globalThis.overlaySpec = null;
globalThis.makeOverlay = spec => {
    if(spec.mod!==snapshot.module){dispatch("overlay.open",spec);return;}
    overlaySpec=spec;
};
globalThis.dismissOverlay = ()=>{if(!overlaySpec)dispatch("overlay.close");overlaySpec=null;};
globalThis.pins = new Set();
globalThis.dispatch = (name,args={})=>{
    if(name==="terminal.pin") {if(args.pinned)pins.add(args.terminal);else pins.delete(args.terminal);return;}
    action={name,args}; if(actions.length<32) actions.push(action);
};

globalThis.picture = path => new Element("image").source(path);

globalThis.snapshot = {};
globalThis.action = null;
// A builder method the bridge doesn't have is listed as unsupported and does nothing, so one
// unknown style call doesn't take the whole view down. (`then` stays undefined: an element
// returned from async code must not look like a promise.)
const elementTraps = {get(target, key, receiver) {
    if (key in target || typeof key !== "string" || key === "then" || key === "toJSON")
        return Reflect.get(target, key, receiver);
    unsupported.add(key);
    return () => receiver;
}};
class Element {
    constructor(type = "column") {
        this.node = {type, children: []};
        // handlers kept until the element is drawn (read to see whether they were set)
        this.down = this.move = this.sizeChange = undefined;
        return new Proxy(this, elementTraps);
    }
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
    py(v){return this.pt(v).pb(v);}
    max_h(v){this.node.maxHeight=v;return this;}
    ml(v){this.node.ml=v;return this;}
    right(v){this.node.rightOffset=v;return this;}
    bottom(v){this.node.bottomOffset=v;return this;}
    opacity(v){this.node.opacity=v;return this;}
    font_family(v){this.node.family=v;return this;}
    line_height(v){this.node.lineHeight=v;return this;}
    overflow_hidden(){this.node.clip=true;return this;}
    overflow_x_scroll(){this.node.scrollX=true;return this;}
    overflow_y_scroll(){this.node.scroll=true;return this;}
    whitespace_nowrap(){this.node.shrink=false;return this;}
    text_right(){this.node.textRight=true;return this;}
    shadow_md(){this.node.shadow=4;return this;}
    shadow_xl(){this.node.shadow=9;return this;}
    transition(key,spec){(this.node.transition??={})[key]=spec;return this;}
    on_scroll_wheel(f){this.node.wheel=handlers.push(f)-1;return this;}
    pt(v){this.node.padTop=v;return this;}
    mx(v){this.node.mx=v;return this;}
    my(v){this.node.my=v;return this;}
    mt(v){this.node.mt=v;return this;}
    mr(v){this.node.mr=v;return this;}
    border(v){this.node.border=v;return this;}
    border_1(){return this.border(1);}
    border_2(){return this.border(2);}
    // Popup content: drawn as a layer over the trigger (still clipped by its pane, unlike GPUI)
    content(v){const c=v?.node??v;if(c&&typeof c==="object"){c.absolute=true;this.node.children.push(c);}unsupported.add("Popup.content (clipped)");return this;}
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
    actions=[];changes.clear();
    for(const [key,value] of Object.entries(snapshot.shared??{}))store.set(key,value);
    for(const r of snapshot.host_results??[]){
        const resolve=pendingHost.get(r.request);
        if(resolve){pendingHost.delete(r.request);resolve({code:r.code,stdout:"",stderr:r.stderr??""});}
    }
    const edit=snapshot.edit;
    if(edit && inputs.has(edit.id)){
        // only typing changes the text: focus and blur carry what the field showed, which may be
        // older than a value the script just set
        const input=inputs.get(edit.id);
        if(edit.event==="change"||edit.event==="submit")input.text=edit.text;
        input.events[edit.event]?.({},cx);
    }
    for(const p of snapshot.panes??[])p.pinned=pins.has(p.address);
    if(!initialized){ component.init?.(snapshot.props ?? {},cx); initialized=true; }
    for(const t of timers) if(Date.now()>=t.next){t.next=Date.now()+t.ms;t.f(cx);}
    actions=[];
    if(snapshot.drag){
        const [from,to]=snapshot.drag;
        const down=dragSources.get(from),up=dragTargets.get(to);
        if(down && up){down({},cx);up({},cx);}
    } else if (click >= 0) handlers[click]?.({},cx);
    const command = actions.length>1?{name:"batch",commands:actions.slice()}:action;
    handlers = [];dragSources.clear();dragTargets.clear();
    const root = component.render(cx);
    root?.notifySize?.();
    let popup;
    if(overlaySpec){
        const before=snapshot.props;
        snapshot.props={...overlaySpec.props,overlay:"local"};
        const view=component.render(cx);
        popup={tree:view?.node??view,width:overlaySpec.width,height:overlaySpec.height,close:handlers.push(dismissOverlay)-1};
        snapshot.props=before;
    }
    const result = JSON.stringify({writes:Object.fromEntries(changes),popup,tree: root?.node ?? root, command, unsupported:[...unsupported],
        notices: notices.splice(0), dirty, badge, storage: storageDirty ? Object.fromEntries(storage) : undefined});
    dirty = false; badge = undefined; storageDirty = false;
    if (result.length > 65536) throw Error("Component too large");
    return result;
};
