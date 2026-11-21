use soukoban::prelude::*;

#[derive(Clone)]
pub struct Board {
    pub map: Map,
    actions: Actions,
    undone_actions: Actions,
}

impl Board {
    /// Creates a new board with the specified level.
    pub fn with_map(map: Map) -> Self {
        Self {
            map,
            actions: Actions::new(),
            undone_actions: Actions::new(),
        }
    }

    /// Returns the action that moving in the specified direction would perform.
    fn next_action(&self, direction: Direction) -> Option<Action> {
        let player_next_position = self.map.player_position() + Point::from(direction);
        if self.map[player_next_position].intersects(Tiles::Wall) {
            return None;
        }
        if self.map[player_next_position].intersects(Tiles::Box) {
            let box_next_position = player_next_position + Point::from(direction);
            if self.map[box_next_position].intersects(Tiles::Box | Tiles::Wall) {
                return None;
            }
            return Some(Action::Push(direction));
        }
        Some(Action::Move(direction))
    }

    /// Applies the action for the specified direction to the map.
    fn step(&mut self, direction: Direction) -> Option<Action> {
        let action = self.next_action(direction)?;
        let player_next_position = self.map.player_position() + Point::from(direction);
        if action.is_shift() {
            self.map.set_box_position(
                player_next_position,
                player_next_position + Point::from(direction),
            );
        }
        self.map.set_player_position(player_next_position);
        Some(action)
    }

    /// Checks if the player can move or push in the specified direction.
    pub fn moveable(&self, direction: Direction) -> bool {
        self.next_action(direction).is_some()
    }

    /// Moves the player or pushes a box in the specified direction.
    pub fn do_action(&mut self, direction: Direction) {
        if let Some(action) = self.step(direction) {
            self.actions.push(action);
            self.undone_actions.clear();
        }
    }

    /// Undoes the last push.
    pub fn undo_push(&mut self) {
        while let Some(history) = self.actions.last() {
            if history.is_shift() {
                self.undo_move();
                return;
            }
            self.undo_move();
        }
    }

    /// Undoes the last move.
    pub fn undo_move(&mut self) {
        debug_assert!(!self.actions.is_empty());
        let history = self.actions.pop().unwrap();
        let direction = history.direction();
        if history.is_shift() {
            let box_position = self.map.player_position() + Point::from(direction);
            let player_position = self.map.player_position();
            self.map.set_box_position(box_position, player_position);
        }
        let player_prev_position = self.map.player_position() - Point::from(direction);
        self.map.set_player_position(player_prev_position);
        self.undone_actions.push(history);
    }

    /// Redoes the last push.
    pub fn redo_push(&mut self) {
        while let Some(history) = self.undone_actions.last() {
            if history.is_shift() {
                self.redo_move();
                return;
            }
            self.redo_move();
        }
    }

    /// Redoes the last move.
    pub fn redo_move(&mut self) {
        debug_assert!(!self.undone_actions.is_empty());
        let action = self.undone_actions.pop().unwrap();
        self.step(action.direction()).unwrap();
        self.actions.push(action);
    }

    /// Checks if the level is solved.
    pub fn is_solved(&self) -> bool {
        self.map.box_positions() == self.map.goal_positions()
    }

    pub fn actions(&self) -> &Actions {
        &self.actions
    }

    /// Returns the player's current orientation.
    pub fn player_orientation(&self) -> Direction {
        self.actions
            .last()
            .map(|action| action.direction())
            .unwrap_or(Direction::Down)
    }
}

impl From<Map> for Board {
    fn from(map: Map) -> Self {
        Self::with_map(map)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board(level: &str) -> Board {
        let level = Level::load_nth_from_str(level, 0).unwrap();
        Board::from(Map::from(level))
    }

    #[test]
    fn moves_and_stops_at_wall() {
        let mut board = board("#######\n#@  #$#\n#   #.#\n#######");

        assert!(board.moveable(Direction::Right));
        board.do_action(Direction::Right);
        board.do_action(Direction::Right);
        assert_eq!(board.map.player_position(), Point::new(3, 1));

        assert!(!board.moveable(Direction::Right));
        board.do_action(Direction::Right);
        assert_eq!(board.map.player_position(), Point::new(3, 1));

        assert_eq!(board.actions().moves(), 2);
        assert_eq!(board.actions().shifts(), 0);
    }

    #[test]
    fn does_not_push_box_into_wall() {
        let mut board = board("######\n#@$#.#\n######");

        assert!(!board.moveable(Direction::Right));
        board.do_action(Direction::Right);

        assert_eq!(board.map.player_position(), Point::new(1, 1));
        assert!(board.map.box_positions().contains(&Point::new(2, 1)));
        assert!(board.actions().is_empty());
    }

    #[test]
    fn undoes_pushes() {
        let mut board = board("######\n#@$ .#\n######");
        board.do_action(Direction::Right);
        board.do_action(Direction::Right);
        assert!(board.is_solved());

        board.undo_push();
        assert_eq!(board.map.player_position(), Point::new(2, 1));
        assert!(board.map.box_positions().contains(&Point::new(3, 1)));
        assert!(!board.is_solved());
        assert_eq!(board.actions().shifts(), 1);

        board.undo_push();
        assert_eq!(board.map.player_position(), Point::new(1, 1));
        assert!(board.map.box_positions().contains(&Point::new(2, 1)));
        assert!(board.actions().is_empty());
    }

    #[test]
    fn redo_keeps_remaining_history() {
        let mut board = board("######\n#@$ .#\n######");
        board.do_action(Direction::Right);
        board.do_action(Direction::Right);
        board.undo_move();
        board.undo_move();

        board.redo_move();
        assert_eq!(board.map.player_position(), Point::new(2, 1));
        assert!(board.map.box_positions().contains(&Point::new(3, 1)));
        assert_eq!(board.actions().shifts(), 1);

        board.redo_move();
        assert_eq!(board.map.player_position(), Point::new(3, 1));
        assert!(board.is_solved());
    }

    #[test]
    fn new_action_clears_redo_history() {
        let mut board = board("#######\n# @$ .#\n#######");
        board.do_action(Direction::Right);
        board.undo_move();
        board.do_action(Direction::Left);
        board.redo_push();

        assert_eq!(board.map.player_position(), Point::new(1, 1));
        assert!(board.map.box_positions().contains(&Point::new(3, 1)));
        assert_eq!(board.actions().moves(), 1);
        assert_eq!(board.actions().shifts(), 0);
    }
}
