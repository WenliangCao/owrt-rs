//! Shared semantics of one-shot defaults whose upstream contract commits a whole UCI package.
use owrt_uci::{Context, Error, OptionValue, Ptr, file, ops};

pub fn commit_legacy(
    ctx: &mut Context<'_>,
    key: &[u8],
    old: &[u8],
    new: &[u8],
) -> owrt_uci::Result<bool> {
    let mut ptr = Ptr::default();
    match ops::lookup_ptr(ctx, &mut ptr, Some(key), true) {
        Ok(()) => {}
        Err(Error::NotFound) => return Ok(false),
        Err(error) => return Err(error),
    }
    let (Some(package), Some(section), Some(option)) = (ptr.p, ptr.s, ptr.o) else {
        return Ok(false);
    };
    let value = &ctx.root[package].sections[section].options[option].value;
    let legacy = match value {
        OptionValue::Str(value) => value.as_slice() == old,
        OptionValue::List(values) => {
            matches!(values.as_slice(), [value] if value.as_slice() == old)
        }
    };
    if !legacy {
        return Ok(false);
    }
    ptr.value = Some(new.to_vec());
    ops::set(ctx, &mut ptr, false)?;
    // Saving and replaying the standard pending package is part of the old
    // hook's contract. Neither invent a private committed snapshot nor flush
    // unrelated pending values on an already migrated/custom configuration.
    file::commit(ctx, package, false)?;
    Ok(true)
}
