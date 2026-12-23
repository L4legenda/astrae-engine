use super::*;

// Minimal binary FBX with two takes. 7.5 changed all header words to u64.
// The second take and every subsequent record must be relocated on deletion.
fn binary_fbx(version: u32) -> Vec<u8> {
    struct File {
        bytes: Vec<u8>,
        width: usize,
    }
    impl File {
        fn number(&mut self, value: usize) {
            self.bytes
                .extend_from_slice(&(value as u64).to_le_bytes()[..self.width]);
        }

        fn record(
            &mut self,
            name: &str,
            count: usize,
            props: &[u8],
            children: impl FnOnce(&mut Self),
        ) {
            let start = self.bytes.len();
            self.number(0);
            self.number(count);
            self.number(props.len());
            self.bytes.push(name.len() as u8);
            self.bytes.extend(name.as_bytes());
            self.bytes.extend(props);
            children(self);
            let end = self.bytes.len() as u64;
            self.bytes[start..start + self.width].copy_from_slice(&end.to_le_bytes()[..self.width]);
        }

        fn null(&mut self) {
            self.bytes.resize(self.bytes.len() + 3 * self.width + 1, 0);
        }
    }
    let mut f = File {
        bytes: b"Kaydara FBX Binary  \0\x1a\0".to_vec(),
        width: if version >= 7500 { 8 } else { 4 },
    };
    f.bytes.extend(version.to_le_bytes());
    f.record("Objects", 0, &[], |f| {
        for (id, name) in [(10i64, "One"), (11, "Two")] {
            let mut props = vec![b'L'];
            props.extend(id.to_le_bytes());
            for value in [format!("{name}\0\x01AnimStack"), String::new()] {
                props.push(b'S');
                props.extend((value.len() as u32).to_le_bytes());
                props.extend(value.as_bytes());
            }
            f.record("AnimationStack", 3, &props, |_| {});
        }
        f.null();
    });
    f.record("Connections", 0, &[], File::null);
    f.null();
    f.bytes.extend([0; 20]);
    f.bytes.resize((f.bytes.len() + 1).next_multiple_of(16), 0);
    f.bytes.extend(version.to_le_bytes());
    f.bytes.extend([0; 136]);
    f.bytes
}

#[test]
fn animation_delete_binary_fbx_preserves_later_records_and_footer_alignment() {
    for version in [7400, 7500] {
        let input = binary_fbx(version);
        let edit = Removal {
            path: "model.fbx".into(),
            before: Revision::of(&input),
            index: 0,
            count: 2,
            name: "One".into(),
        };
        let output = fbx::remove(&input, &edit).unwrap();
        assert!(output.len() < input.len());
        assert_eq!((output.len() - 140) % 16, 0);
        let scene = ufbx::load_memory(&output, Default::default()).unwrap();
        assert_eq!(scene.anim_stacks.len(), 1);
        assert_eq!(scene.anim_stacks[0].element.name, "Two");
    }
}
