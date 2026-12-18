// SPDX-License-Identifier: MIT OR Apache-2.0
//! [`Session::call_by_ref`]: a method call with by-reference arguments (`byref.rs`), answering
//! the return value and every by-reference argument as the server left it.
//!
//! It follows [`Session::call`] step by step: the same name and count checks, queue, timeout,
//! busy rule, gone-candidate probes, error mapping (`DISP_E_TYPEMISMATCH` names the argument in
//! the caller's order) and claim. The outputs are converted like the result, in one budget with
//! it, and their objects go into the handle table together with the result's: all of them when
//! they fit, none otherwise.

use windows::Win32::System::Com::IDispatch;

use super::byref::{Argument, CallOutputs, Making, Slot};
use super::error::{Access, AutomationError};
use super::gone::{Asked, confirm_gone, handle_of};
use super::handles::HandleTable;
use super::invoke::{self, MAX_ARGUMENTS};
use super::value::Value;
use super::variant::{self, Budget, OwnedVariant, Raw};
use super::worker::{Session, Target, Ticket, Worker};

/// The arguments as sent, and the storage the by-reference ones point into.
struct Built {
    sent: Vec<OwnedVariant>,
    slots: Vec<Slot>,
}

/// Builds every argument; the by-reference ones only once every slot is in place, so no pointer
/// can outlive a move of its slot.
fn build(
    table: &HandleTable<IDispatch>,
    name: &str,
    args: &[Argument],
) -> Result<Built, AutomationError> {
    let mut budget = Budget::new();
    let resolve = |handle| table.get(handle).cloned();
    let mut slots = Vec::new();
    // `None` marks a by-reference position.
    let mut plain = Vec::with_capacity(args.len());
    for (index, arg) in args.iter().enumerate() {
        let context = format!("{name} argument {index}");
        match arg {
            Argument::Value(value) => {
                plain.push(Some(variant::to_variant(value, &mut budget, &resolve, &context)?));
            }
            Argument::ByRef(byref) => {
                let mut making =
                    Making { budget: &mut budget, resolve: &resolve, context: &context };
                slots.push(Slot::new(byref, &mut making)?);
                plain.push(None);
            }
        }
    }
    let mut references = slots.iter_mut().map(Slot::reference);
    let mut sent = Vec::with_capacity(plain.len());
    for value in plain {
        // Each `None` takes the next slot's reference: they are in the same order.
        sent.extend(value.or_else(|| references.next()));
    }
    Ok(Built { sent, slots })
}

/// The result and every slot, copied; the variants keep owning what they hold.
fn read_all(
    result: &OwnedVariant,
    slots: &[Slot],
    name: &str,
) -> Result<(Raw, Vec<Raw>), AutomationError> {
    let mut budget = Budget::new();
    let raw = variant::from_variant(result.get(), &mut budget, &format!("the result of {name}"))?;
    let mut outputs = Vec::with_capacity(slots.len());
    for (index, slot) in slots.iter().enumerate() {
        outputs.push(slot.read(&mut budget, &format!("output {index} of {name}"))?);
    }
    Ok((raw, outputs))
}

/// The return value and the outputs from the one array they were moved into the table as.
fn split(all: Value) -> CallOutputs {
    match all {
        Value::Array(items) => {
            let mut items = items.into_iter();
            let value = items.next().unwrap_or(Value::Empty);
            CallOutputs { value, outputs: items.collect() }
        }
        value => CallOutputs { value, outputs: Vec::new() },
    }
}

impl Worker {
    /// The worker's side of [`Session::call_by_ref`]; see `Worker::member` for each step.
    fn call_by_ref(
        &mut self,
        ticket: &Ticket<'_>,
        target: Target,
        name: &str,
        args: &[Argument],
    ) -> Result<CallOutputs, AutomationError> {
        let disp = self.target(target)?;
        let Built { sent, slots } = build(&self.table, name, args)?;
        let outcome = invoke::dispid(&disp, name, Access::Call, args.len())
            .and_then(|id| invoke::invoke(&disp, id, name, Access::Call, sent, None));
        let outcome = confirm_gone(Asked { object: &disp, target }, name, outcome);
        drop(disp);
        // On any error the slots drop here, freeing what they hold.
        let result = self.watch(target, handle_of(target), outcome)?;
        let read = read_all(&result, &slots, name);
        drop(result);
        drop(slots);
        let (raw, outputs) = self.watch(target, None, read)?;
        let all = Raw::Array(std::iter::once(raw).chain(outputs).collect());
        // The room is checked before the claim, as for a plain call.
        if variant::object_count(&all) > self.table.free() {
            drop(all);
            return Err(AutomationError::HandleTableFull { limit: self.table.limit() });
        }
        if !ticket.claim() {
            drop(all);
            return Err(AutomationError::WorkerGone);
        }
        variant::into_value(all, &mut self.table).map(split)
    }
}

impl Session {
    /// Calls method `name` of `target` (`DISPATCH_METHOD`) with positional `args`, some passed
    /// by reference ([`Argument::ByRef`]), and returns the result with every by-reference
    /// argument as the server left it, in the order they were passed. Objects among them go
    /// into the handle table like a result's. Each by-reference argument is sent with exactly
    /// the type its [`ByRefKind`](super::ByRefKind) names.
    ///
    /// # Errors
    ///
    /// As [`Session::call`]; also [`AutomationError::UnsupportedType`] or
    /// [`AutomationError::OutOfRange`] for a start value that does not fit its kind, before
    /// anything is sent.
    pub fn call_by_ref(
        &self,
        target: Target,
        name: &str,
        args: &[Argument],
    ) -> Result<CallOutputs, AutomationError> {
        invoke::validate_name(name)?;
        if args.len() > MAX_ARGUMENTS {
            return Err(AutomationError::TooManyArguments {
                given: args.len(),
                limit: MAX_ARGUMENTS,
            });
        }
        let args = args.to_vec();
        let owned = name.to_owned();
        self.submit(name, move |worker, ticket| {
            worker.call_by_ref(ticket, target, &owned, &args)
        })
    }
}
