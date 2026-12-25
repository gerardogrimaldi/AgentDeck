import { View, div } from "gpui-kit";
import { h_flex, v_flex } from "gpui-base";
import { panes, props, run } from "herdr";
import { tint } from "./colors.js";

export default class Pulse extends View {
    render() {
        const sessions = panes();
        const active = sessions.filter(p => p.status === "working").length;
        return v_flex().gap(9)
            .child(div().text_size(19).child(props().title))
            .child(h_flex().gap(8)
                .child(div().text_color("#53e0c1").child(active + " working"))
                .child(div().text_color("#9ba8bb").child(sessions.length + " open")))
            .children(sessions.map(p => v_flex()
                .bg("#202639").p(10).rounded(9).gap(4)
                .child(div().text_color("#ffffff").child(p.name))
                .child(div().text_color(tint(p.status)).child(p.space + " / " + p.status))
                .on_click(() => run("pane.focus", {id:p.id}))))
            .child(div().bg("#364076").p(9).rounded(8).text_color("#ffffff")
                .child("Search commands").on_click(() => run("app.palette")));
    }
}
