//! Draws the part of the test page with the graphics card, through the OpenGL
//! that the window itself is drawn with.
//!
//! It draws into a picture of its own first, because the window has neither a
//! depth buffer nor smooth edges, and lays that over the page.
//!
//! This is the boundary to OpenGL, so `unsafe` is allowed here. All of its
//! functions need the window's context to be current, on its thread; that is so
//! while egui paints, which is when [`Part::paint`] is called. Every object is
//! made and used in that one context.

use std::sync::{Arc, Mutex, PoisonError};

use eframe::egui::{Rect, Shape, epaint};
use eframe::egui_glow::{CallbackFn, Painter, ShaderVersion};
use eframe::glow::{self, HasContext as _};

use crate::model::{Model, View};

/// Samples for each pixel, if the graphics card has as many.
const SAMPLES: i32 = 8;

const VERTEX: &str = "
uniform mat4 view;
uniform mat3 turn;
in vec3 place;
in vec3 normal;
in float marked;
out vec3 facing;
out float accent;
void main() {
    gl_Position = view * vec4(place, 1.0);
    facing = turn * normal;
    accent = marked;
}
";

const FRAGMENT: &str = "
uniform vec3 body;
uniform vec3 stands_out;
uniform vec3 light;
in vec3 facing;
in float accent;
out vec4 ink;
void main() {
    vec3 n = normalize(facing);
    // The side that is seen.
    if (n.z < 0.0) n = -n;
    float bright = 0.32 + 0.78 * max(dot(n, light), 0.0);
    float shine = 0.35 * pow(max(dot(n, normalize(light + vec3(0.0, 0.0, 1.0))), 0.0), 24.0);
    ink = vec4(min(mix(body, stands_out, accent) * bright + shine, 1.0), 1.0);
}
";

/// One triangle over everything.
const OVER_VERTEX: &str = "
in vec2 corner;
out vec2 at;
void main() {
    at = corner * 0.5 + 0.5;
    gl_Position = vec4(corner, 0.0, 1.0);
}
";

const OVER_FRAGMENT: &str = "
uniform sampler2D picture;
in vec2 at;
out vec4 ink;
void main() { ink = texture(picture, at); }
";

/// The part, which stays on the graphics card once it was drawn.
#[derive(Clone, Default)]
pub struct Part(Arc<Mutex<State>>);

#[derive(Default)]
enum State {
    #[default]
    New,
    Ready(Drawing),
    /// It was tried, and does not work here.
    Failed,
}

impl Part {
    /// Whether this computer cannot draw it.
    pub fn failed(&self) -> bool {
        let state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        matches!(*state, State::Failed)
    }

    /// The part in `rect`, to be added to what is painted.
    pub fn paint(&self, rect: Rect, view: View) -> Shape {
        let state = self.0.clone();
        let paint = CallbackFn::new(move |info, painter: &Painter| {
            let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
            let gl = painter.gl();
            if matches!(*state, State::New) {
                *state = match Drawing::new(gl) {
                    Ok(drawing) => State::Ready(drawing),
                    Err(e) => {
                        eprintln!("tidy3dmouse-settings: the part cannot be drawn: {e}");
                        State::Failed
                    }
                };
            }
            let State::Ready(drawing) = &mut *state else {
                return;
            };
            let v = info.viewport_in_pixels();
            let place = [v.left_px, v.from_bottom_px, v.width_px, v.height_px];
            if let Err(e) = drawing.draw(gl, painter, place, &view) {
                eprintln!("tidy3dmouse-settings: the part cannot be drawn: {e}");
                *state = State::Failed;
            }
        });
        Shape::Callback(epaint::PaintCallback {
            rect,
            callback: Arc::new(paint),
        })
    }
}

/// Its objects are freed with the window's context, when the program ends.
struct Drawing {
    part: glow::Program,
    over: glow::Program,
    shape: glow::VertexArray,
    corners: glow::VertexArray,
    /// How many corners the triangles have together.
    count: i32,
    picture: Option<Picture>,
}

/// What the part is drawn into.
struct Picture {
    size: [i32; 2],
    /// With several samples for each pixel, and depth.
    fine: glow::Framebuffer,
    /// With one, for the page.
    plain: glow::Framebuffer,
    texture: glow::Texture,
    buffers: [glow::Renderbuffer; 2],
}

fn bytes(numbers: &[f32]) -> Vec<u8> {
    numbers.iter().flat_map(|v| v.to_ne_bytes()).collect()
}

impl Drawing {
    fn new(gl: &glow::Context) -> Result<Self, String> {
        if gl.version().major < 3 {
            return Err(format!("OpenGL 3 is needed, this is {:?}", gl.version()));
        }
        let numbers = Model::default().numbers();
        let part = program(gl, VERTEX, FRAGMENT, &["place", "normal", "marked"])?;
        let over = program(gl, OVER_VERTEX, OVER_FRAGMENT, &["corner"])?;
        let shape = array(gl, &numbers, &[3, 3, 1])?;
        let corners = array(gl, &[-1.0, -1.0, 3.0, -1.0, -1.0, 3.0], &[2])?;
        Ok(Self {
            part,
            over,
            shape,
            corners,
            count: (numbers.len() / 7) as i32,
            picture: None,
        })
    }

    fn draw(
        &mut self,
        gl: &glow::Context,
        painter: &Painter,
        [left, bottom, width, height]: [i32; 4],
        view: &View,
    ) -> Result<(), String> {
        let size = [width.max(1), height.max(1)];
        if self.picture.as_ref().is_none_or(|p| p.size != size) {
            if let Some(old) = self.picture.take() {
                old.delete(gl);
            }
            let made = Picture::new(gl, size);
            if made.is_err() {
                // SAFETY: see the top of the file.
                unsafe { gl.bind_framebuffer(glow::FRAMEBUFFER, painter.intermediate_fbo()) };
            }
            self.picture = Some(made?);
        }
        let Some(picture) = &self.picture else {
            return Ok(());
        };
        let [w, h] = size;
        // SAFETY: see the top of the file. The arrays have `count` and three
        // corners. egui sets everything that is changed here again, except for
        // the framebuffer and the depth test, which are put back.
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(picture.fine));
            gl.viewport(0, 0, w, h);
            gl.disable(glow::SCISSOR_TEST);
            gl.disable(glow::BLEND);
            gl.enable(glow::DEPTH_TEST);
            gl.depth_mask(true);
            gl.depth_func(glow::LESS);
            gl.clear_color(0.0, 0.0, 0.0, 0.0);
            gl.clear_depth_f32(1.0);
            gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT);
            gl.use_program(Some(self.part));
            let at = |name| gl.get_uniform_location(self.part, name);
            gl.uniform_matrix_4_f32_slice(at("view").as_ref(), false, &view.matrix);
            gl.uniform_matrix_3_f32_slice(at("turn").as_ref(), false, &view.turn);
            for (name, v) in [
                ("body", view.body),
                ("stands_out", view.accent),
                ("light", view.light),
            ] {
                gl.uniform_3_f32_slice(at(name).as_ref(), &v);
            }
            gl.bind_vertex_array(Some(self.shape));
            gl.draw_arrays(glow::TRIANGLES, 0, self.count);
            gl.disable(glow::DEPTH_TEST);

            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(picture.fine));
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(picture.plain));
            let (all, near) = (glow::COLOR_BUFFER_BIT, glow::NEAREST);
            gl.blit_framebuffer(0, 0, w, h, 0, 0, w, h, all, near);

            gl.bind_framebuffer(glow::FRAMEBUFFER, painter.intermediate_fbo());
            gl.viewport(left, bottom, w, h);
            gl.enable(glow::SCISSOR_TEST);
            gl.enable(glow::BLEND);
            gl.use_program(Some(self.over));
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(picture.texture));
            let sampler = gl.get_uniform_location(self.over, "picture");
            gl.uniform_1_i32(sampler.as_ref(), 0);
            gl.bind_vertex_array(Some(self.corners));
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
            gl.bind_vertex_array(None);
        }
        Ok(())
    }
}

impl Picture {
    fn new(gl: &glow::Context, size: [i32; 2]) -> Result<Self, String> {
        let [w, h] = size;
        // SAFETY: see the top of the file.
        unsafe {
            let samples = SAMPLES.min(gl.get_parameter_i32(glow::MAX_SAMPLES));
            let fine = gl.create_framebuffer()?;
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fine));
            let buffer = |format, place| -> Result<_, String> {
                let kind = glow::RENDERBUFFER;
                let buffer = gl.create_renderbuffer()?;
                gl.bind_renderbuffer(kind, Some(buffer));
                gl.renderbuffer_storage_multisample(kind, samples, format, w, h);
                gl.framebuffer_renderbuffer(glow::FRAMEBUFFER, place, kind, Some(buffer));
                Ok(buffer)
            };
            let buffers = [
                buffer(glow::RGBA8, glow::COLOR_ATTACHMENT0)?,
                buffer(glow::DEPTH_COMPONENT24, glow::DEPTH_ATTACHMENT)?,
            ];
            let mut status = [gl.check_framebuffer_status(glow::FRAMEBUFFER), 0];

            let plain = gl.create_framebuffer()?;
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(plain));
            let texture = gl.create_texture()?;
            let kind = glow::TEXTURE_2D;
            gl.bind_texture(kind, Some(texture));
            let none = glow::PixelUnpackData::Slice(None);
            let (inside, rgba) = (glow::RGBA8 as i32, glow::RGBA);
            gl.tex_image_2d(kind, 0, inside, w, h, 0, rgba, glow::UNSIGNED_BYTE, none);
            for (name, value) in [
                (glow::TEXTURE_MIN_FILTER, glow::NEAREST),
                (glow::TEXTURE_MAG_FILTER, glow::NEAREST),
                (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
            ] {
                gl.tex_parameter_i32(kind, name, value as i32);
            }
            let place = glow::COLOR_ATTACHMENT0;
            gl.framebuffer_texture_2d(glow::FRAMEBUFFER, place, kind, Some(texture), 0);
            status[1] = gl.check_framebuffer_status(glow::FRAMEBUFFER);
            let made = Self {
                size,
                fine,
                plain,
                texture,
                buffers,
            };
            if status != [glow::FRAMEBUFFER_COMPLETE; 2] {
                made.delete(gl);
                return Err(format!("no picture of {w} x {h}: {status:x?}"));
            }
            Ok(made)
        }
    }

    fn delete(self, gl: &glow::Context) {
        // SAFETY: see the top of the file; nothing else uses them.
        unsafe {
            gl.delete_framebuffer(self.fine);
            gl.delete_framebuffer(self.plain);
            gl.delete_texture(self.texture);
            for buffer in self.buffers {
                gl.delete_renderbuffer(buffer);
            }
        }
    }
}

/// `inputs` get the places 0, 1, 2...
fn program(
    gl: &glow::Context,
    vertex: &str,
    fragment: &str,
    inputs: &[&str],
) -> Result<glow::Program, String> {
    let version = ShaderVersion::get(gl);
    if !version.is_new_shader_interface() {
        return Err(format!("the shaders are too old: {version:?}"));
    }
    let start = match version.is_embedded() {
        true => "precision highp float;\n",
        false => "",
    };
    // SAFETY: see the top of the file.
    unsafe {
        let program = gl.create_program()?;
        for (kind, text) in [
            (glow::VERTEX_SHADER, vertex),
            (glow::FRAGMENT_SHADER, fragment),
        ] {
            let shader = gl.create_shader(kind)?;
            let declaration = version.version_declaration();
            gl.shader_source(shader, &format!("{declaration}{start}{text}"));
            gl.compile_shader(shader);
            if !gl.get_shader_compile_status(shader) {
                return Err(gl.get_shader_info_log(shader));
            }
            gl.attach_shader(program, shader);
            // It goes with the program.
            gl.delete_shader(shader);
        }
        for (i, name) in (0..).zip(inputs) {
            gl.bind_attrib_location(program, i, name);
        }
        gl.link_program(program);
        match gl.get_program_link_status(program) {
            true => Ok(program),
            false => Err(gl.get_program_info_log(program)),
        }
    }
}

/// Numbers for each corner, in groups of these sizes.
fn array(gl: &glow::Context, numbers: &[f32], groups: &[i32]) -> Result<glow::VertexArray, String> {
    let each = size_of::<f32>() as i32;
    let stride = groups.iter().sum::<i32>() * each;
    // SAFETY: see the top of the file. The groups are inside of the stride,
    // and the buffer has whole ones.
    unsafe {
        let array = gl.create_vertex_array()?;
        gl.bind_vertex_array(Some(array));
        let buffer = gl.create_buffer()?;
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(buffer));
        gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &bytes(numbers), glow::STATIC_DRAW);
        let mut offset = 0;
        for (i, &size) in (0..).zip(groups) {
            gl.enable_vertex_attrib_array(i);
            gl.vertex_attrib_pointer_f32(i, size, glow::FLOAT, false, stride, offset);
            offset += size * each;
        }
        gl.bind_vertex_array(None);
        Ok(array)
    }
}
