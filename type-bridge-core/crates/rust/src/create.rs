//! A model's create value in application JSON, and a read model printed
//! back as the same JSON.
//!
//! The JSON is the object TypeDB's `fetch { $x.* }` prints: keys are the
//! schema's labels (`in-stock`), values are spelled as `fetch` spells them.
//! The core reads and prints it; this module only hands it the text.

use std::fmt;
use std::marker::PhantomData;

use serde::de::{Deserialize, Deserializer, Error as _};
use serde::ser::{Error as _, Serialize, Serializer};
use serde_json::value::RawValue;
use type_bridge_contract::codec::from_canonical_json;
use type_bridge_contract::id::TypeId;
use type_bridge_orm::ProjectedCreate;

use crate::__codegen::{CompleteModel, IntoHydratedSnapshot, Model, ThingModel};
use crate::Result;
use crate::error::Error;
use crate::schema::PlanSchema;

/// A create value of `M`, checked by the core against every rule the
/// schema declares for `M`'s fields.
///
/// Load one from a supplier's or a client's JSON with
/// [`Create::from_json`] or `serde_json::from_str`, then write it with the
/// generated `put_from` or `insert_from` (the example is ignored because it
/// needs a generated package and a live database):
///
/// ```ignore
/// let coke: type_bridge::Create<Item> = serde_json::from_str(feed)?;
/// db.write(Item::put_from(coke)).await?;
/// ```
///
/// A refused document fails with the core's code (for example
/// `regex_constraint_violation`) before anything is sent. Through serde
/// the code begins the error's message.
pub struct Create<M> {
    pub(crate) value: ProjectedCreate,
    marker: PhantomData<fn() -> M>,
}

impl<M> Clone for Create<M> {
    fn clone(&self) -> Self {
        Self {
            value: self.value.clone(),
            marker: PhantomData,
        }
    }
}

impl<M> fmt::Debug for Create<M> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_tuple("Create").field(&self.value).finish()
    }
}

impl<M: ThingModel> Create<M>
where
    M::Schema: PlanSchema,
{
    /// Load a create value from one JSON object keyed by the schema's
    /// labels, as `fetch { $x.* }` prints it.
    pub fn from_json(json: &str) -> Result<Self> {
        let installed = M::Schema::package().verify_and_install()?;
        let value = ProjectedCreate::try_from_json(&installed, type_id::<M>()?, json)
            .map_err(Error::from_sdk)?;
        Ok(Self {
            value,
            marker: PhantomData,
        })
    }
}

impl<'de, M: ThingModel> Deserialize<'de> for Create<M>
where
    M::Schema: PlanSchema,
{
    /// Reads the JSON text as it is, so an integer never passes through a
    /// float. For `serde_json` only (`from_str`, `from_reader`,
    /// `from_value`); another format's deserializer fails with "expected
    /// any valid JSON value".
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let text = Box::<RawValue>::deserialize(deserializer)?;
        Self::from_json(text.get()).map_err(D::Error::custom)
    }
}

/// A value the generated `put_from` and `insert_from` of `M` write: a
/// [`Create`] of `M`, or a read `M`, written again with every field it
/// holds.
pub trait IntoCreate<M>: sealed::Sealed {
    #[doc(hidden)]
    fn __create(self) -> Result<ProjectedCreate>;
}

mod sealed {
    pub trait Sealed {}
}

impl<M> sealed::Sealed for Create<M> {}
impl<M> IntoCreate<M> for Create<M> {
    fn __create(self) -> Result<ProjectedCreate> {
        Ok(self.value)
    }
}

impl<M: CompleteModel> sealed::Sealed for &M {}
impl<M: CompleteModel + IntoHydratedSnapshot + Clone> IntoCreate<M> for &M
where
    M::Schema: PlanSchema,
{
    fn __create(self) -> Result<ProjectedCreate> {
        let installed = M::Schema::package().verify_and_install()?;
        let thing = crate::projected_codec::project_snapshot_inferred(self.clone(), &installed)?;
        let fields = thing
            .fields()
            .iter()
            .filter(|(_, values)| !values.is_empty())
            .map(|(field, values)| (field.clone(), values.clone()))
            .collect();
        ProjectedCreate::try_new(&installed, thing.type_id().clone(), fields, Vec::new())
            .map_err(Error::from_sdk)
    }
}

/// Print a read model as `fetch { $x.* }` prints it; the generated
/// `Serialize` of each entity model. The text goes out as a `serde_json`
/// raw value, which only `serde_json`'s serializers read: serde gives a
/// `Serialize` impl no way to tell which format called it.
#[doc(hidden)]
pub fn __serialize_model<M, S>(model: &M, serializer: S) -> std::result::Result<S::Ok, S::Error>
where
    M: CompleteModel + IntoHydratedSnapshot + Clone,
    M::Schema: PlanSchema,
    S: Serializer,
{
    let json = print_model(model).map_err(S::Error::custom)?;
    let raw = RawValue::from_string(json).map_err(S::Error::custom)?;
    raw.serialize(serializer)
}

fn print_model<M>(model: &M) -> Result<String>
where
    M: CompleteModel + IntoHydratedSnapshot + Clone,
    M::Schema: PlanSchema,
{
    let installed = M::Schema::package().verify_and_install()?;
    let thing = crate::projected_codec::project_snapshot_inferred(model.clone(), &installed)?;
    thing.to_json(&installed).map_err(Error::from_sdk)
}

fn type_id<M: Model>() -> Result<TypeId> {
    from_canonical_json(M::TYPE_ID_JSON.as_bytes()).map_err(Error::from_contract_diagnostic)
}
