use std::any::{Any, TypeId};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Entity {
    index: u32,
    generation: u32,
}

struct Slot {
    generation: u32,
    alive: bool,
}

struct SparseSet<T> {
    // A candidate row, never a membership flag. Holes and removed slots may
    // point at any row: position() checks both the index and the generation.
    sparse: Vec<u32>,
    entities: Vec<Entity>,
    values: Vec<T>,
}

impl<T> Default for SparseSet<T> {
    fn default() -> Self {
        Self {
            sparse: Vec::new(),
            entities: Vec::new(),
            values: Vec::new(),
        }
    }
}

impl<T> SparseSet<T> {
    fn position(&self, entity: Entity) -> Option<usize> {
        let position = *self.sparse.get(entity.index as usize)? as usize;
        (self.entities.get(position) == Some(&entity)).then_some(position)
    }

    fn insert(&mut self, entity: Entity, value: T) -> Option<T> {
        if let Some(position) = self.position(entity) {
            return Some(std::mem::replace(&mut self.values[position], value));
        }
        let index = entity.index as usize;
        if index >= self.sparse.len() {
            self.sparse.resize(index + 1, 0);
        }
        // At most one row per live u32 entity index.
        self.sparse[index] = self.values.len() as u32;
        self.entities.push(entity);
        self.values.push(value);
        None
    }

    fn remove(&mut self, entity: Entity) -> Option<T> {
        let position = self.position(entity)?;
        self.entities.swap_remove(position);
        if let Some(moved) = self.entities.get(position) {
            self.sparse[moved.index as usize] = position as u32;
        }
        Some(self.values.swap_remove(position))
    }

    fn get(&self, entity: Entity) -> Option<&T> {
        Some(&self.values[self.position(entity)?])
    }

    /// Components inserted together often have matching dense rows. The
    /// smaller set drives the join, so the row always exists in this set.
    fn joined(&self, row: usize, entity: Entity) -> Option<&T> {
        if self.entities[row] == entity {
            Some(&self.values[row])
        } else {
            self.get(entity)
        }
    }
}

struct Storage {
    set: Box<dyn Any>,
    remove: fn(&mut dyn Any, Entity),
}

#[derive(Default)]
pub struct World {
    slots: Vec<Slot>,
    free: Vec<u32>,
    components: HashMap<TypeId, Storage>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeadEntity;

impl World {
    pub fn spawn(&mut self) -> Entity {
        let index = self.free.pop().unwrap_or_else(|| {
            let index = u32::try_from(self.slots.len()).expect("entity index exhausted");
            self.slots.push(Slot {
                generation: 0,
                alive: false,
            });
            index
        });
        let slot = &mut self.slots[index as usize];
        slot.alive = true;
        Entity {
            index,
            generation: slot.generation,
        }
    }

    pub fn contains(&self, entity: Entity) -> bool {
        self.slots
            .get(entity.index as usize)
            .is_some_and(|slot| slot.alive && slot.generation == entity.generation)
    }

    pub fn despawn(&mut self, entity: Entity) -> bool {
        if !self.contains(entity) {
            return false;
        }
        for storage in self.components.values_mut() {
            (storage.remove)(&mut *storage.set, entity);
        }
        let slot = &mut self.slots[entity.index as usize];
        slot.alive = false;
        if let Some(generation) = slot.generation.checked_add(1) {
            slot.generation = generation;
            self.free.push(entity.index);
        }
        true
    }

    pub fn insert<T: 'static>(
        &mut self,
        entity: Entity,
        value: T,
    ) -> Result<Option<T>, DeadEntity> {
        if !self.contains(entity) {
            return Err(DeadEntity);
        }
        let storage = self
            .components
            .entry(TypeId::of::<T>())
            .or_insert_with(|| Storage {
                set: Box::new(SparseSet::<T>::default()),
                remove: |set, entity| {
                    set.downcast_mut::<SparseSet<T>>().unwrap().remove(entity);
                },
            });
        Ok(storage
            .set
            .downcast_mut::<SparseSet<T>>()
            .unwrap()
            .insert(entity, value))
    }

    pub fn remove<T: 'static>(&mut self, entity: Entity) -> Option<T> {
        self.set_mut::<T>()?.remove(entity)
    }

    pub fn get<T: 'static>(&self, entity: Entity) -> Option<&T> {
        self.set::<T>()?.get(entity)
    }

    pub fn get_mut<T: 'static>(&mut self, entity: Entity) -> Option<&mut T> {
        let set = self.set_mut::<T>()?;
        let position = set.position(entity)?;
        Some(&mut set.values[position])
    }

    pub fn query<T: 'static>(&self) -> impl Iterator<Item = (Entity, &T)> {
        self.set::<T>()
            .into_iter()
            .flat_map(|set| set.entities.iter().copied().zip(&set.values))
    }

    pub fn query2<A: 'static, B: 'static>(&self) -> impl Iterator<Item = (Entity, &A, &B)> {
        self.set::<A>()
            .zip(self.set::<B>())
            .into_iter()
            .flat_map(|(a, b)| {
                let drive_a = a.entities.len() <= b.entities.len();
                let entities = if drive_a { &a.entities } else { &b.entities };
                entities
                    .iter()
                    .copied()
                    .enumerate()
                    .filter_map(move |(row, entity)| {
                        if drive_a {
                            Some((entity, &a.values[row], b.joined(row, entity)?))
                        } else {
                            Some((entity, a.joined(row, entity)?, &b.values[row]))
                        }
                    })
            })
    }

    fn set<T: 'static>(&self) -> Option<&SparseSet<T>> {
        self.components.get(&TypeId::of::<T>())?.set.downcast_ref()
    }

    fn set_mut<T: 'static>(&mut self) -> Option<&mut SparseSet<T>> {
        self.components
            .get_mut(&TypeId::of::<T>())?
            .set
            .downcast_mut()
    }
}

type Command = Box<dyn FnOnce(&mut World)>;

/// Structural edits queued by a system and applied at the end of its stage.
#[derive(Default)]
pub struct Commands {
    pending: Vec<Command>,
}

impl Commands {
    pub fn push(&mut self, command: impl FnOnce(&mut World) + 'static) {
        self.pending.push(Box::new(command));
    }

    pub fn apply(&mut self, world: &mut World) {
        for command in self.pending.drain(..) {
            command(world);
        }
    }
}

type System<C> = fn(&mut World, &mut Commands, &C);

/// Executes stage systems in registration order before applying structural edits.
pub struct Stage<C> {
    systems: Vec<System<C>>,
    commands: Commands,
}

impl<C> Stage<C> {
    pub fn new(systems: Vec<System<C>>) -> Self {
        Self {
            systems,
            commands: Commands::default(),
        }
    }

    pub fn run(&mut self, world: &mut World, context: &C) {
        for system in &self.systems {
            system(world, &mut self.commands, context);
        }
        self.commands.apply(world);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_id_cannot_touch_reused_slot() {
        let mut world = World::default();
        let old = world.spawn();
        world.insert(old, 1u32).unwrap();
        assert!(world.despawn(old));
        let new = world.spawn();
        assert_eq!(old.index, new.index);
        world.insert(new, 2u32).unwrap();
        assert_eq!(world.insert(old, 0u32), Err(DeadEntity));
        assert_eq!(world.remove::<u32>(old), None);
        assert!(!world.despawn(old));
        assert_eq!(world.get::<u32>(new), Some(&2));
    }

    #[test]
    fn sparse_holes_and_removed_rows_never_alias_live_components() {
        let mut world = World::default();
        let hole = world.spawn();
        let first = world.spawn();
        let last = world.spawn();
        world.insert(first, 10u32).unwrap();
        world.insert(last, 20u32).unwrap();
        world.insert(hole, true).unwrap();
        assert_eq!(world.get::<u32>(hole), None);
        assert_eq!(world.query2::<bool, u32>().count(), 0);
        assert_eq!(world.remove::<u32>(first), Some(10));
        assert_eq!(world.get_mut::<u32>(first), None);
        assert_eq!(world.get::<u32>(last), Some(&20));
        assert_eq!(world.remove::<u32>(last), Some(20));
        assert_eq!(world.remove::<u32>(last), None);
        world.insert(hole, 30u32).unwrap();
        assert_eq!(world.get::<u32>(last), None);
        assert_eq!(world.insert(first, 40u32), Ok(None));
        assert_eq!(
            world.query2::<u32, bool>().collect::<Vec<_>>(),
            [(hole, &30, &true)]
        );
    }

    #[test]
    fn dense_swap_and_both_join_orders() {
        let mut world = World::default();
        let first = world.spawn();
        let second = world.spawn();
        let other = world.spawn();
        world.insert(first, 10u32).unwrap();
        world.insert(second, 20u32).unwrap();
        world.insert(other, 30u32).unwrap();
        world.insert(other, "mesh").unwrap();
        assert_eq!(world.remove::<u32>(first), Some(10));
        assert_eq!(
            world.query2::<u32, &str>().collect::<Vec<_>>(),
            [(other, &30, &"mesh")]
        );
        assert_eq!(
            world.query2::<&str, u32>().collect::<Vec<_>>(),
            [(other, &"mesh", &30)]
        );
        assert_eq!(world.query2::<bool, u32>().count(), 0);
    }

    #[test]
    fn joins_mix_matching_rows_reordered_components_and_holes() {
        let mut world = World::default();
        let ids: Vec<_> = (0..6).map(|_| world.spawn()).collect();
        for (i, &id) in ids.iter().enumerate() {
            world.insert(id, i as u32).unwrap();
        }
        for i in [0, 4, 2, 5] {
            world.insert(ids[i], 10 + i as i32).unwrap();
        }
        world.remove::<u32>(ids[4]);
        let expected = [(0, 10), (2, 12), (5, 15)];
        assert_eq!(
            world
                .query2::<u32, i32>()
                .map(|(_, &a, &b)| (a, b))
                .collect::<Vec<_>>(),
            expected
        );
        assert_eq!(
            world
                .query2::<i32, u32>()
                .map(|(_, &b, &a)| (a, b))
                .collect::<Vec<_>>(),
            expected
        );
        assert_eq!(world.query2::<u32, u32>().count(), 5);
    }

    #[test]
    fn commands_apply_after_the_stage() {
        let mut world = World::default();
        let entity = world.spawn();
        let mut stage = Stage::new(vec![
            |_, commands, entity: &Entity| {
                let entity = *entity;
                commands.push(move |world| {
                    world.insert(entity, true).unwrap();
                });
            },
            |world, _, entity| assert!(world.get::<bool>(*entity).is_none()),
        ]);
        stage.run(&mut world, &entity);
        assert_eq!(world.get::<bool>(entity), Some(&true));
    }
}
