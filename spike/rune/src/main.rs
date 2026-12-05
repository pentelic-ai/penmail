use rune::{AppSpec, Cx, El, col, text};

fn view(_: &(), _: &mut Cx<()>) -> El {
    col().w_full().h_full().child(text("Penmail spike"))
}

fn main() {
    rune::run(AppSpec::new("Penmail Spike", (320.0, 200.0), || (), view));
}
