use astrae_assets::authoring::{Document, Node};

pub(super) const STARTER: &str = "main.scene";

pub(super) struct StarterModel {
    pub file: &'static str,
    pub bytes: &'static [u8],
    pub label: &'static str,
    pub category: &'static str,
    pub position: [f32; 3],
    pub color: [f32; 3],
}

pub(super) fn models(starter: bool) -> &'static [StarterModel] {
    if !starter {
        return &[];
    }
    static MODELS: [StarterModel; 3] = [
        StarterModel {
            file: "cube.glb",
            bytes: include_bytes!("../../../../assets/crate.glb"),
            label: "Cube",
            category: "Примитивы",
            position: [0., 0.5, 0.],
            color: Node::DEFAULT_COLOR,
        },
        StarterModel {
            file: "superhero_female.glb",
            bytes: include_bytes!("../../art/starter/superhero_female.glb"),
            label: "Heroine",
            category: "Персонажи",
            position: [-1.9, 0., 0.],
            color: [0.26, 0.56, 0.85],
        },
        StarterModel {
            file: "superhero_male.glb",
            bytes: include_bytes!("../../art/starter/superhero_male.glb"),
            label: "Hero",
            category: "Персонажи",
            position: [1.9, 0., 0.],
            color: [0.34, 0.76, 0.55],
        },
    ];
    &MODELS
}

pub(super) fn document(models: &[StarterModel]) -> Document {
    let mut document = Document::new("Main".into());
    for (index, model) in models.iter().enumerate() {
        let mut node = Node::new(
            index as u64 + 1,
            model.label.into(),
            Some(model.file.into()),
        );
        node.transform.translation = model.position;
        node.color = model.color;
        document.nodes.push(node);
    }
    document
}
