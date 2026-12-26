//! A second question can point back to a picture the person already gave this conversation.
//! The pixel coordinates travel with the question. The PNG stays with its first answer.

use yonda_protocol::call::{Call, CallState, Kept, PictureMark, PictureReference, state};

use super::{Calls, KEPT_FOR, conversation};

impl Calls {
    fn shared_answer(&self, asking: &Call, number: u32, now: u64) -> Result<Kept, String> {
        let kept = self
            .one(number)
            .map_err(|error| error.to_string())?
            .filter(|kept| kept.call.number == number && conversation(&kept.call) == conversation(asking))
            .ok_or_else(|| format!("no call {number} in this conversation"))?;
        if kept.call.at.saturating_add(KEPT_FOR) < now {
            return Err(format!("the picture from call {number} has expired"));
        }
        if !matches!(state(&kept), CallState::Answered | CallState::Taken) {
            return Err(format!("call {number} has no answer"));
        }
        Ok(kept)
    }

    pub(super) fn point_back(&self, asking: &Call, number: u32, mark: PictureMark) -> Result<PictureReference, String> {
        let kept = self.shared_answer(asking, number, asking.at)?;
        // Replying again still costs one lookup of the original, never a chain of images.
        let reference = if let Some(previous) = kept.call.on_picture {
            PictureReference { mark, ..previous }
        } else {
            let Some((app, frame)) = kept
                .call
                .window
                .zip(kept.answer.and_then(|answer| answer.window_picture))
            else {
                return Err(format!("call {number} was not answered with a window picture"));
            };
            PictureReference {
                source: number,
                source_at: kept.call.at,
                app,
                width: frame.width,
                height: frame.height,
                mark,
            }
        };
        // Faults such as a deleted file should not summon the person.
        self.read_still(asking, &reference, asking.at)?;
        Ok(reference)
    }

    /// The only picture served to a viewer is the one referenced by a waiting question.
    /// Recheck the conversation, age and dimensions even if a different process made it.
    pub fn picture(&self, number: u32, now: u64) -> Result<Vec<u8>, String> {
        let asking = self.waiting(number)?;
        let reference = asking
            .on_picture
            .as_ref()
            .ok_or("this call does not point at an earlier picture")?;
        self.read_still(&asking, reference, now)
    }

    fn read_still(&self, asking: &Call, reference: &PictureReference, now: u64) -> Result<Vec<u8>, String> {
        let PictureReference {
            source, width, height, ..
        } = *reference;
        if !reference.mark.fits(width, height) {
            return Err(format!(
                "--at is outside the {width}×{height} picture from call {source}"
            ));
        }
        let original = self.shared_answer(asking, source, now)?;
        let missing = || format!("the original window picture from call {source} is unavailable");
        if original.call.at != reference.source_at
            || original.call.window.as_ref() != Some(&reference.app)
            || original.call.on_picture.is_some()
            || original
                .answer
                .and_then(|answer| answer.window_picture)
                .is_none_or(|frame| (frame.width, frame.height) != (width, height))
        {
            return Err(missing());
        }
        let png = self.store.read_picture(source).map_err(|_| missing())?;
        // The dimensions at the start of the PNG must agree with the coordinate space.
        if !png.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")
            || !png.ends_with(b"\0\0\0\0IEND\xaeB\x60\x82")
            || png.get(16..20) != Some(&width.to_be_bytes())
            || png.get(20..24) != Some(&height.to_be_bytes())
        {
            return Err(missing());
        }
        Ok(png)
    }
}
