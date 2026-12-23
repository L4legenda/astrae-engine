use serde_json::json;

// One skinned triangle, a rigid accessory, two identically named clips and an
// unnamed one-key pose. No game assets or installed exporter are required.
pub(crate) fn animated_glb() -> Vec<u8> {
    let mut binary = Vec::new();
    let mut views = Vec::new();
    let mut add = |values: &[f32]| {
        views.push(json!({"buffer":0,"byteOffset":binary.len(),"byteLength":std::mem::size_of_val(values)}));
        binary.extend(values.iter().flat_map(|v| v.to_le_bytes()));
    };
    add(&[-0.35, 0., 0., 0.35, 0., 0., 0., 0.7, 0.]);
    add(&[0.; 3]); // Twelve zero joint indices (u8).
    add(&[1., 0., 0., 0., 1., 0., 0., 0., 1., 0., 0., 0.]);
    add(&[0., 1.5, 0., 0., 1.5, 0., 0., 1.5, 0.]);
    add(&[0., 1.]);
    add(&[0., 0., 0., 1.5, 0., 0.]);
    // Tangent, value, tangent for each of two weight keys.
    add(&[0., 0., 0., 0., 1., 0.]);
    let clip = |path: &str, node, input, output| {
        json!({
            "samplers":[{"input":input,"output":output}],
            "channels":[{"sampler":0,"target":{"node":node,"path":path}}]
        })
    };
    let mut walk = clip("translation", 2, 4, 5);
    let mut morph = clip("weights", 0, 4, 8);
    morph["samplers"][0]["interpolation"] = "CUBICSPLINE".into();
    walk["name"] = "test".into();
    morph["name"] = "morph".into();
    let mut accessory = clip("translation", 1, 4, 5);
    accessory["name"] = "test".into();
    let doc = json!({
        "asset":{"version":"2.0"}, "buffers":[{"byteLength":binary.len()}],
        "bufferViews":views, "accessors":[
            {"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[-0.35,0,0],"max":[0.35,0.7,0]},
            {"bufferView":1,"componentType":5121,"count":3,"type":"VEC4"},
            {"bufferView":2,"componentType":5126,"count":3,"type":"VEC4"},
            {"bufferView":3,"componentType":5126,"count":3,"type":"VEC3","min":[0,1.5,0],"max":[0,1.5,0]},
            {"bufferView":4,"componentType":5126,"count":2,"type":"SCALAR","min":[0],"max":[1]},
            {"bufferView":5,"componentType":5126,"count":2,"type":"VEC3"},
            {"bufferView":4,"componentType":5126,"count":1,"type":"SCALAR","min":[0],"max":[0]},
            {"bufferView":5,"byteOffset":12,"componentType":5126,"count":1,"type":"VEC3"},
            {"bufferView":6,"componentType":5126,"count":6,"type":"SCALAR"}
        ],
        "nodes":[{"mesh":0,"skin":0},{"mesh":1,"name":"Hat","translation":[0,3,0]},{}],
        "skins":[{"joints":[2]}],
        "meshes":[
            {"primitives":[{"attributes":{"POSITION":0,"JOINTS_0":1,"WEIGHTS_0":2},"targets":[{"POSITION":3}],"material":0}],"weights":[0]},
            {"primitives":[{"attributes":{"POSITION":0},"material":0}]}
        ],
        "materials":[{"name":"Test","doubleSided":true}],
        "scenes":[{"nodes":[0,1,2]}],"scene":0,
        "animations":[walk,morph,clip("translation",2,6,7),accessory]
    });
    let mut json = serde_json::to_vec(&doc).unwrap();
    json.resize(json.len().next_multiple_of(4), b' ');
    let size = json.len() + binary.len() + 28;
    let mut glb = b"glTF".to_vec();
    glb.extend(2u32.to_le_bytes());
    glb.extend((size as u32).to_le_bytes());
    for (data, tag) in [(json, b"JSON"), (binary, b"BIN\0")] {
        glb.extend((data.len() as u32).to_le_bytes());
        glb.extend(tag);
        glb.extend(data);
    }
    glb
}
