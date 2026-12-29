// Miku Push! is a simple, lightweight, and open-source WeTransfer alternative for desktop.
// Copyright (C) 2025  Miku Push! Team
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
// GNU General Public License for more details.
//
// You should have received a copy of the GNU General Public License
// along with this program.  If not, see <https://www.gnu.org/licenses/>.

use crate::database::{DbError, DbPool};
use crate::schema::servers as servers_table;
use crate::server::Server;
use chrono::NaiveDateTime;
use diesel::prelude::*;
use uuid::Uuid;

#[derive(Debug, Clone, Queryable, Insertable, Selectable, AsChangeset)]
#[diesel(table_name = crate::schema::servers)]
#[diesel(check_for_backend(diesel::sqlite::Sqlite))]
pub struct ServerModel {
    pub id: String,
    pub url: String,
    pub name: String,
    pub icon: Option<String>,
    pub alias: Option<String>,
    pub use_alias: bool,
    pub added_at: NaiveDateTime,
    pub connected_at: Option<NaiveDateTime>,
    pub testing: bool,
    pub connected: bool,
    pub healthy: bool,
}

impl TryFrom<ServerModel> for Server {
    type Error = DbError;

    fn try_from(model: ServerModel) -> Result<Self, Self::Error> {
        Ok(Self {
            id: Uuid::parse_str(model.id.as_str())?,
            url: model.url,
            name: model.name,
            icon: model.icon,
            alias: model.alias,
            use_alias: model.use_alias,
            added_at: model.added_at.and_utc(),
            connected_at: model
                .connected_at
                .map(|connected_at| connected_at.and_utc()),
            testing: model.testing,
            connected: model.connected,
            healthy: model.healthy,
        })
    }
}

impl From<Server> for ServerModel {
    fn from(model: Server) -> Self {
        Self {
            id: model.id.to_string(),
            url: model.url,
            name: model.name,
            icon: model.icon,
            alias: model.alias,
            use_alias: model.use_alias,
            added_at: model.added_at.naive_utc(),
            connected_at: model
                .connected_at
                .map(|connected_at| connected_at.naive_utc()),
            testing: model.testing,
            connected: model.connected,
            healthy: model.healthy,
        }
    }
}

pub struct ServerRepository {
    connection_pool: DbPool,
}

impl ServerRepository {
    pub fn new(db: DbPool) -> Self {
        Self {
            connection_pool: db,
        }
    }

    pub fn find_all(&self) -> Result<Vec<Server>, DbError> {
        let mut connection = self.connection_pool.get()?;
        let entities = servers_table::table
            .select(ServerModel::as_select())
            .load::<ServerModel>(&mut connection)?;

        let models: Vec<Server> = entities
            .iter()
            .map(|entity| entity.clone().try_into())
            .filter_map(Result::ok)
            .collect();

        Ok(models)
    }

    pub fn find_by_id(&self, id: Uuid) -> Result<Option<Server>, DbError> {
        let mut connection = self.connection_pool.get()?;
        let entity = servers_table::table
            .find(id.to_string())
            .first::<ServerModel>(&mut connection)
            .optional()?;

        let entity = entity.map(|entity| entity.try_into().ok()).unwrap_or(None);

        Ok(entity)
    }

    pub fn find_by_url(&self, url: String) -> Result<Vec<Server>, DbError> {
        let mut connection = self.connection_pool.get()?;
        let entities = servers_table::table
            .filter(servers_table::url.eq(url))
            .load::<ServerModel>(&mut connection)?;

        let entities = entities
            .into_iter()
            .map(|entity| entity.try_into().ok())
            .filter(Option::is_some)
            .map(Option::unwrap)
            .collect();

        Ok(entities)
    }

    pub fn find_connected(&self) -> Result<Option<Server>, DbError> {
        let mut connection = self.connection_pool.get()?;
        let entity = servers_table::table
            .filter(servers_table::connected.eq(true))
            .first::<ServerModel>(&mut connection)
            .optional()?;

        let entity = entity.map(|entity| entity.try_into().ok()).unwrap_or(None);

        Ok(entity)
    }

    pub fn find_recent(&self) -> Result<Vec<Server>, DbError> {
        let mut connection = self.connection_pool.get()?;
        let entities = servers_table::table
            .filter(servers_table::connected_at.is_not_null())
            .order(servers_table::connected_at.desc())
            .limit(5)
            .select(ServerModel::as_select())
            .load::<ServerModel>(&mut connection)?;

        let models: Vec<Server> = entities
            .iter()
            .map(|entity| entity.clone().try_into())
            .filter_map(Result::ok)
            .collect();

        Ok(models)
    }

    pub fn update_connected(&self, id: Uuid) -> Result<Server, DbError> {
        let mut connection = self.connection_pool.get()?;
        let connected_at = chrono::Utc::now();
        let server_id = id.to_string();

        connection.transaction(|connection| {
            diesel::update(servers_table::table.filter(servers_table::connected.eq(true)))
                .set(servers_table::connected.eq(false))
                .execute(connection)?;

            diesel::update(servers_table::table.find(&server_id))
                .set((
                    servers_table::connected.eq(true),
                    servers_table::connected_at.eq(connected_at.naive_utc()),
                    servers_table::healthy.eq(true),
                ))
                .execute(connection)?;

            servers_table::table
                .find(&server_id)
                .first::<ServerModel>(connection)?
                .try_into()
        })
    }

    pub(super) fn update_alias(
        &self,
        id: Uuid,
        alias: Option<&str>,
        use_alias: bool,
    ) -> Result<Server, DbError> {
        let mut connection = self.connection_pool.get()?;
        let server_id = id.to_string();

        connection.transaction(|connection| {
            diesel::update(servers_table::table.find(&server_id))
                .set((
                    servers_table::alias.eq(alias),
                    servers_table::use_alias.eq(use_alias),
                ))
                .execute(connection)?;

            servers_table::table
                .find(&server_id)
                .first::<ServerModel>(connection)?
                .try_into()
        })
    }

    pub(super) fn update_metadata(
        &self,
        id: Uuid,
        name: &str,
        icon: Option<&str>,
    ) -> Result<(), DbError> {
        let mut connection = self.connection_pool.get()?;
        diesel::update(servers_table::table.find(id.to_string()))
            .set((servers_table::name.eq(name), servers_table::icon.eq(icon)))
            .execute(&mut connection)?;
        Ok(())
    }

    pub fn save(&self, server: Server) -> Result<(), DbError> {
        let existing = self.find_by_id(server.id)?;
        let model: ServerModel = server.into();

        if existing.is_none() {
            self.insert(&model)?;
        } else {
            self.update(&model)?;
        }

        Ok(())
    }

    fn insert(&self, model: &ServerModel) -> Result<(), DbError> {
        let mut connection = self.connection_pool.get()?;
        diesel::insert_into(servers_table::table)
            .values(model)
            .execute(&mut connection)?;
        Ok(())
    }

    fn update(&self, model: &ServerModel) -> Result<(), DbError> {
        let mut connection = self.connection_pool.get()?;
        diesel::update(servers_table::table)
            .filter(servers_table::id.eq(&model.id))
            .set(model)
            .execute(&mut connection)?;
        Ok(())
    }

    pub fn delete(&self, id: Uuid) -> Result<(), DbError> {
        let mut connection = self.connection_pool.get()?;
        diesel::delete(servers_table::table)
            .filter(servers_table::id.eq(id.to_string()))
            .execute(&mut connection)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::{DbPool, tests::test_database_connection};
    use chrono::{Duration, Utc};
    use serial_test::serial;
    use uuid::Uuid;

    #[test]
    #[serial]
    fn server_repository_find_all_should_return_all() {
        let db = test_database_connection();
        let mut connection = db.get().unwrap();
        clean(&mut connection);

        let repository = ServerRepository::new(db.clone());
        let expected: Vec<Server> = insert_many_test_servers(&db, 10);

        let actual: Vec<Server> = repository.find_all().unwrap();

        assert_eq!(expected.len(), actual.len());
    }

    #[test]
    #[serial]
    fn server_repository_find_by_id_should_find_existing() {
        let db = test_database_connection();
        let mut connection = db.get().unwrap();
        clean(&mut connection);

        let repository = ServerRepository::new(db.clone());
        let expected: Server = insert_test_server(&db);

        let actual: Option<Server> = repository.find_by_id(expected.id).unwrap();

        assert_eq!(true, actual.is_some());
        assert_eq!(expected, actual.unwrap());
    }

    #[test]
    #[serial]
    fn server_repository_find_by_id_should_not_find_not_existing() {
        let db = test_database_connection();
        let mut connection = db.get().unwrap();
        clean(&mut connection);

        let repository = ServerRepository::new(db.clone());

        let actual: Option<Server> = repository.find_by_id(Uuid::new_v4()).unwrap();

        assert_eq!(true, actual.is_none());
    }

    #[test]
    #[serial]
    fn server_repository_save_should_insert_new_model() {
        let db = test_database_connection();
        let mut connection = db.get().unwrap();
        clean(&mut connection);

        let repository = ServerRepository::new(db.clone());
        let server = Server::test();

        repository.save(server.clone()).unwrap();
        let existing = find_by_id(server.id, &mut connection);

        assert_eq!(true, existing.is_some());
        assert_eq!(server, existing.unwrap().try_into().unwrap());
    }

    #[test]
    #[serial]
    fn server_repository_update_connected_should_set_connected() {
        let db = test_database_connection();
        let mut connection = db.get().unwrap();
        clean(&mut connection);

        let repository = ServerRepository::new(db.clone());

        let not_connected_server = insert_test_server(&db);
        let expected_connected_server = insert_test_server(&db);

        repository
            .update_connected(expected_connected_server.id)
            .expect("update_connected failed");

        let connected = repository.find_connected().unwrap();
        assert!(connected.is_some());

        let connected_server = connected.unwrap();
        assert_eq!(expected_connected_server.id, connected_server.id);
        assert!(connected_server.connected_at.is_some());

        let not_connected_model = find_by_id(not_connected_server.id, &mut connection).unwrap();
        assert_eq!(false, not_connected_model.connected);
    }

    #[test]
    #[serial]
    fn server_repository_metadata_and_alias_updates_should_preserve_each_others_fields() {
        let db = test_database_connection();
        let server = insert_test_server(&db);
        let repository = ServerRepository::new(db);

        repository
            .update_metadata(server.id, "Updated server", Some("new.png"))
            .unwrap();
        let edited = repository
            .update_alias(server.id, Some("My server"), true)
            .unwrap();
        assert_eq!("Updated server", edited.name);
        assert_eq!(Some("new.png"), edited.icon.as_deref());

        repository
            .update_metadata(server.id, "Renamed server", None)
            .unwrap();
        let connected = repository.update_connected(server.id).unwrap();
        assert_eq!("Renamed server", connected.name);
        assert_eq!(None, connected.icon);
        assert_eq!(Some("My server"), connected.alias.as_deref());
        assert!(connected.use_alias);
        assert!(connected.healthy);
    }

    #[test]
    #[serial]
    fn server_repository_find_by_url_should_find_existing() {
        let db = test_database_connection();
        let mut connection = db.get().unwrap();
        clean(&mut connection);

        let repository = ServerRepository::new(db.clone());
        let test_url = "https://example.com".to_string();
        let expected = insert_test_server_with_url(&db, test_url.clone());

        let actual = repository.find_by_url(test_url).unwrap();

        assert_eq!(1, actual.len());
        assert_eq!(expected.id, actual[0].id);
        assert_eq!(expected.url, actual[0].url);
    }

    #[test]
    #[serial]
    fn server_repository_find_by_url_should_return_empty_when_not_found() {
        let db = test_database_connection();
        let mut connection = db.get().unwrap();
        clean(&mut connection);

        let repository = ServerRepository::new(db.clone());
        insert_test_server(&db);

        let actual = repository
            .find_by_url("https://nonexistent.com".to_string())
            .unwrap();

        assert_eq!(0, actual.len());
    }

    #[test]
    #[serial]
    fn server_repository_find_by_url_should_find_multiple() {
        let db = test_database_connection();
        let mut connection = db.get().unwrap();
        clean(&mut connection);

        let repository = ServerRepository::new(db.clone());
        let test_url = "https://example.com".to_string();

        let server1 = insert_test_server_with_url(&db, test_url.clone());
        let server2 = insert_test_server_with_url(&db, test_url.clone());
        let server3 = insert_test_server_with_url(&db, test_url.clone());

        // Insert a server with a different URL to ensure filtering works
        insert_test_server_with_url(&db, "https://other.com".to_string());

        let actual = repository.find_by_url(test_url).unwrap();

        assert_eq!(3, actual.len());

        let ids: Vec<Uuid> = actual.iter().map(|s| s.id).collect();
        assert!(ids.contains(&server1.id));
        assert!(ids.contains(&server2.id));
        assert!(ids.contains(&server3.id));
    }

    #[test]
    #[serial]
    fn server_repository_find_recent_should_return_last_five_connected_servers() {
        let db = test_database_connection();
        let mut connection = db.get().unwrap();
        clean(&mut connection);

        let repository = ServerRepository::new(db.clone());
        let base_time = Utc::now();
        let mut expected = vec![];

        for index in 0..7 {
            let server = insert_test_server_with_connected_at(
                &db,
                Some(base_time + Duration::minutes(index)),
            );

            if index >= 2 {
                expected.push(server.id);
            }
        }

        insert_test_server_with_connected_at(&db, None);

        let actual = repository.find_recent().unwrap();

        expected.reverse();
        let actual_ids: Vec<Uuid> = actual.iter().map(|server| server.id).collect();

        assert_eq!(5, actual.len());
        assert_eq!(expected, actual_ids);
    }

    #[test]
    #[serial]
    fn server_repository_delete_should_delete_existing() {
        let db = test_database_connection();
        let mut connection = db.get().unwrap();
        clean(&mut connection);
        let server = insert_test_server(&db);

        let repository = ServerRepository::new(db.clone());
        repository.delete(server.id).unwrap();
        let existing = find_by_id(server.id, &mut connection);

        assert_eq!(true, existing.is_none());
    }

    #[test]
    #[serial]
    fn server_repository_delete_should_delete_not_existing() {
        let db = test_database_connection();
        let mut connection = db.get().unwrap();
        clean(&mut connection);
        let server = Server::test();

        let repository = ServerRepository::new(db.clone());
        let result = repository.delete(server.id);

        assert_eq!(true, result.is_ok());
    }

    fn insert_test_server(db: &DbPool) -> Server {
        let mut connection = db.get().unwrap();
        let model = Server::test();
        let result = diesel::insert_into(servers_table::table)
            .values::<ServerModel>(model.clone().into())
            .execute(&mut connection);
        println!("insert test server result: {:?}", result);
        model
    }

    fn insert_test_server_with_url(db: &DbPool, url: String) -> Server {
        let mut connection = db.get().unwrap();
        let model = Server::new(Uuid::new_v4(), url, "Test Server".to_string());
        let result = diesel::insert_into(servers_table::table)
            .values::<ServerModel>(model.clone().into())
            .execute(&mut connection);
        println!("insert test server with url result: {:?}", result);
        model
    }

    fn insert_test_server_with_connected_at(
        db: &DbPool,
        connected_at: Option<chrono::DateTime<chrono::Utc>>,
    ) -> Server {
        let mut connection = db.get().unwrap();
        let mut model = Server::new(
            Uuid::new_v4(),
            format!("https://{}.example.com", Uuid::new_v4()),
            "Test Server".to_string(),
        );
        model.connected_at = connected_at;

        let result = diesel::insert_into(servers_table::table)
            .values::<ServerModel>(model.clone().into())
            .execute(&mut connection);
        println!("insert test server with connected_at result: {:?}", result);
        model
    }

    fn insert_many_test_servers(db: &DbPool, count: i8) -> Vec<Server> {
        let mut servers: Vec<Server> = vec![];

        for _ in 0..count {
            servers.push(insert_test_server(db));
        }

        servers
    }

    fn find_by_id(id: Uuid, connection: &mut SqliteConnection) -> Option<ServerModel> {
        servers_table::table
            .find(id.to_string())
            .first::<ServerModel>(connection)
            .optional()
            .unwrap()
    }

    fn clean(connection: &mut SqliteConnection) {
        let _ = diesel::delete(servers_table::table).execute(connection);
    }
}
