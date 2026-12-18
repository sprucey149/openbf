//! What this adapter draws of a look before it is applied, so a menu can
//! say which of a tier's features the machine leaves out. A feature the
//! adapter cannot draw draws its lower setting (Renderer::current_look
//! reports the same once the look is applied).

use crate::{Aa, Ao, BloomStyle, Look, Renderer, Water};

impl Renderer {
    /// The look this adapter would draw for asked: asked, with each feature
    /// it cannot draw at its lower setting. Matches current_look after
    /// set_look(asked) and a frame (a GPU test checks it).
    pub fn drawable(&self, asked: &Look) -> Look {
        let asked = asked.clamped();
        let gl = self.adapter_info.backend == wgpu::Backend::Gl;
        let hdr = asked.hdr && crate::hdr::gl_refusal(gl).is_none();
        let msaa_ok = self.view_formats_ok
            && !self.msaa_refused
            && (self.msaa.is_some() || self.supports(self.msaa_key()));
        Look {
            sun_shadows: asked.sun_shadows && self.depth_load_ok,
            aa: if self.view_formats_ok {
                asked.aa
            } else {
                Aa::Off
            },
            msaa: if msaa_ok { asked.msaa } else { 1 },
            // OpenGL: soft_particles.rs and water_enhanced.rs refuse it.
            soft_particles: asked.soft_particles && !gl && !self.soft_refused,
            pixel_lights: asked.pixel_lights && !self.pixel_lights_refused,
            water: match asked.water {
                Water::Enhanced if gl || self.water_hi_refused => Water::Classic,
                w => w,
            },
            anisotropy: if self.aniso_ok { asked.anisotropy } else { 1 },
            // OpenGL: hdr.rs refuses it.
            hdr,
            // Physical bloom needs the HDR world (bloom_style).
            bloom: if hdr {
                asked.bloom
            } else {
                BloomStyle::Authored
            },
            // OpenGL and adapters without depth loads: ssao.rs refuses it.
            ao: match crate::ssao::refusal(gl, self.depth_load_ok) {
                None if !self.ssao_refused => asked.ao,
                _ => Ao::Off,
            },
            ..asked
        }
    }

    /// The features of asked this adapter leaves out, by their menu names
    /// (Look::left_out), with the sun flare where depth texels cannot load:
    /// it draws at every tier, so no look names it.
    pub fn left_out(&self, asked: &Look) -> Vec<&'static str> {
        let mut out = asked.left_out(&self.drawable(asked));
        if !self.depth_load_ok {
            out.push("the sun flare");
        }
        out
    }

    /// Tests only: whether the sun flare draws (set_sun_flare leaves it out
    /// where depth texels cannot load).
    #[doc(hidden)]
    #[cfg(feature = "test-support")]
    pub fn sun_flare_on(&self) -> bool {
        self.sun_flare.is_some()
    }
}

impl Look {
    /// The features of this look that drawn leaves out, by their menu
    /// names, highest cost first. Empty when drawn draws all of it.
    pub fn left_out(&self, drawn: &Look) -> Vec<&'static str> {
        let mut out = Vec::new();
        if self.ao != drawn.ao {
            out.push("ambient occlusion");
        }
        if self.msaa > drawn.msaa {
            out.push("4x MSAA");
        }
        if self.aa != drawn.aa {
            out.push("FXAA");
        }
        if self.hdr && !drawn.hdr {
            out.push("HDR");
        }
        let physical = |l: &Look| matches!(l.bloom, BloomStyle::Physical(_));
        if physical(self) && !physical(drawn) {
            out.push("soft glow");
        }
        if self.sun_shadows && !drawn.sun_shadows {
            out.push("sun shadows");
        }
        if self.water != drawn.water {
            out.push("Enhanced water");
        }
        if self.soft_particles && !drawn.soft_particles {
            out.push("soft particles");
        }
        if self.pixel_lights && !drawn.pixel_lights {
            out.push("per-pixel lights");
        }
        if self.anisotropy > drawn.anisotropy {
            out.push("anisotropic filtering");
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each feature a drawn look lowers is named once; an equal look names
    /// none.
    #[test]
    fn left_out_names_each_lowered_feature() {
        let top = Look {
            sun_shadows: true,
            aa: Aa::Fxaa,
            msaa: 4,
            soft_particles: true,
            pixel_lights: true,
            water: Water::Enhanced,
            anisotropy: 16,
            hdr: true,
            bloom: BloomStyle::Physical(6),
            ao: Ao::Half,
            ..Look::default()
        };
        assert!(top.left_out(&top).is_empty());
        let gl = Look {
            sun_shadows: false,
            aa: Aa::Off,
            msaa: 1,
            soft_particles: false,
            water: Water::Classic,
            hdr: false,
            bloom: BloomStyle::Authored,
            ao: Ao::Off,
            ..top
        };
        assert_eq!(
            top.left_out(&gl),
            [
                "ambient occlusion",
                "4x MSAA",
                "FXAA",
                "HDR",
                "soft glow",
                "sun shadows",
                "Enhanced water",
                "soft particles"
            ]
        );
        let no_aniso = Look {
            anisotropy: 1,
            pixel_lights: false,
            ..top
        };
        assert_eq!(
            top.left_out(&no_aniso),
            ["per-pixel lights", "anisotropic filtering"]
        );
    }
}
