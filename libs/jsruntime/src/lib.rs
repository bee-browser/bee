#[macro_use]
mod macros;

mod backend;
mod builtins;
mod jobs;
mod lambda;
mod semantics;
mod types;

use itertools::Itertools;

use jsgc::Handle;
use jsgc::HandleMut;
use jsgc::Heap;
use jsgc::Trace;
use jsparser::Symbol;
use jsparser::SymbolRegistry;

use backend::CodeRegistry;
use builtins::Builtins;
use jobs::JobRunner;
use lambda::LambdaKind;
use lambda::LambdaRegistry;
use semantics::Function;
use semantics::Program;
use types::CallContext;
use types::Capture;
use types::ClassElement;
use types::ClassElementKind;
use types::ClassFieldDefinition;
use types::ClassInitializer;
use types::Closure;
use types::Coroutine;
use types::Lambda;
use types::Object;
use types::Promise;
use types::Property;
use types::PropertyKey;
use types::ReturnValue;
use types::Status;

pub use backend::CompileError;
pub use lambda::LambdaId; // TODO: private
pub use types::String;
pub use types::Value;
pub use types::Value2;

logging::define_logger! {}

pub fn initialize() {
    backend::initialize();
}

/// Runtime preferences.
struct RuntimePref {
    /// The maximum depth of the CC stack.
    max_stack_depth: u16,

    /// Enables the scope cleanup checker.
    ///
    /// Insert IR instructions to check if the cleanup for each scope is performed properly.
    /// Immediately panic the current thread evaluating a JavaScript program if the check fails.
    enable_scope_cleanup_checker: bool,

    /// Enables the runtime assertions.
    enable_runtime_assert: bool,
}

impl Default for RuntimePref {
    fn default() -> Self {
        Self {
            max_stack_depth: 4096,
            enable_scope_cleanup_checker: false,
            enable_runtime_assert: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProgramId(u32);

impl ProgramId {
    const INVALID: Self = Self(u32::MAX);

    fn new(index: usize) -> Self {
        debug_assert!(index < u32::MAX as usize);
        Self(index as u32)
    }

    fn index(&self) -> usize {
        debug_assert!(self.0 < u32::MAX);
        self.0 as usize
    }
}

pub type BasicRuntime = Runtime<()>;

impl BasicRuntime {
    pub fn new() -> Self {
        Runtime::with_extension(())
    }
}

pub struct Runtime<X> {
    pref: RuntimePref,
    symbol_registry: SymbolRegistry,
    lambda_registry: LambdaRegistry,
    code_registry: CodeRegistry<X>,
    programs: Vec<Program>,
    heap: Heap,
    builtins: Builtins,
    job_runner: JobRunner,
    monitor: Option<Box<dyn Monitor>>,
    extension: X,
}

impl<X> Runtime<X> {
    pub fn with_extension(extension: X) -> Self {
        let mut heap = Heap::new();
        let builtins = Builtins::new(&mut heap);

        let mut runtime = Self {
            pref: Default::default(),
            symbol_registry: Default::default(),
            lambda_registry: LambdaRegistry::new(),
            code_registry: CodeRegistry::new(),
            programs: vec![],
            heap,
            builtins,
            job_runner: Default::default(),
            monitor: None,
            extension,
        };

        runtime.init_builtin_objects();

        runtime
    }

    pub fn extension(&self) -> &X {
        &self.extension
    }

    pub fn extension_mut(&mut self) -> &mut X {
        &mut self.extension
    }

    pub fn enable_scope_cleanup_checker(&mut self) {
        self.pref.enable_scope_cleanup_checker = true;
    }

    pub fn enable_runtime_assert(&mut self) {
        self.pref.enable_runtime_assert = true;
    }

    pub fn set_monitor(&mut self, monitor: Box<dyn Monitor>) {
        self.monitor = Some(monitor);
    }

    pub fn register_host_function<F, R>(&mut self, name: &str, host_fn: F)
    where
        F: Fn(&mut Self, &[Value]) -> R + Send + Sync + 'static,
        R: Clone + ReturnValue,
    {
        let symbol = self.symbol_registry.intern_str(name);
        logger::debug!(event = "register_host_function", name, ?symbol);
        let lambda = types::into_lambda(host_fn);
        let closure = self.create_closure(lambda, LambdaId::HOST, 0);
        let mut object = self.create_object();
        object.set_prototype(self.builtins.function_prototype);
        object.set_closure(closure);
        // TODO: add `flags` to the arguments.
        let prop = Property::data_xxx(object.into());
        let result = self
            .builtins
            .global_object
            .define_own_property(symbol.into(), prop);
        debug_assert!(matches!(result, Ok(true)));
    }

    /// Performs AOT-compilations of all functions in a program.
    ///
    /// Unused functions are always compiled.
    pub fn compile(&mut self, program_id: ProgramId, optimize: bool) -> Result<(), CompileError> {
        logger::debug!(event = "compile", ?program_id, optimize);
        backend::compile(self, program_id, optimize)
    }

    /// Evaluates statements in a program.
    ///
    /// Functions in a program must be compiled by [`Runtime::compile()`] before the evaluation.
    pub fn evaluate(&mut self, program_id: ProgramId) -> Result<Value2, Value2> {
        logger::debug!(event = "evaluate", ?program_id);
        let lambda_id = self.programs[program_id.index()].entry_lambda_id();
        let lambda = self.code_registry.get_lambda(lambda_id).unwrap();
        let module = self.programs[program_id.index()].module;
        self.call_entry_lambda(lambda_id, lambda, module)
    }

    /// Runs a program.
    ///
    /// Functions will be compiled just before being called for the first time.
    pub fn run(&mut self, program_id: ProgramId, optimize: bool) -> Result<Value2, Value2> {
        logger::debug!(event = "run", ?program_id);
        let lambda_id = self.programs[program_id.index()].entry_lambda_id();
        let lambda = if let Some(lambda) = self.code_registry.get_lambda(lambda_id) {
            lambda
        } else {
            // TODO: compile only top-level statements in the program.
            let function_index = self.programs[program_id.index()].functions.len() - 1;
            let lambda_kind = self.lambda_registry.get(lambda_id).kind;
            if matches!(lambda_kind, LambdaKind::Ramp) {
                debug_assert!(function_index > 0);
                let coroutine_index =
                    self.get_index_of_coroutine_function(program_id, function_index);
                // TODO(fix): handle compilation errors
                backend::compile_function(self, program_id, coroutine_index, optimize).unwrap();
            }
            // TODO(fix): handle compilation errors
            backend::compile_function(self, program_id, function_index, optimize).unwrap();
            self.code_registry.get_lambda(lambda_id).unwrap()
        };
        let module = self.programs[program_id.index()].module;
        let value = self.call_entry_lambda(lambda_id, lambda, module)?;
        // TODO(perf): Memory related to `lambda` can be removed safely after the call.
        // Because the top-level statements are performed only once.
        Ok(value)
    }

    /// Reclaims objects that are not reachable from a specified root objects.
    ///
    /// # Limitations
    ///
    /// * DO NOT CALL this method while calling a lamba function
    ///   * There is no way to collect addresses stored on the native stack as roots
    ///   * This issue will be solved in the future
    ///
    pub fn collect_garbage(&mut self, mut roots: Vec<usize>) {
        let handle = Handle::from_ref(self);
        self.heap.add_tracer(handle);
        self.job_runner.collect_gc_roots(&mut roots);
        roots.push(handle.as_addr());
        self.heap.collect_garbage(&roots);
        self.heap.remove_tracer(handle);
    }

    pub fn heap_stats(&self) -> jsgc::Stats {
        self.heap.stats()
    }

    fn get_function_by_lambda_id(&self, lambda_id: LambdaId) -> &Function {
        let lambda_info = self.lambda_registry.get(lambda_id);
        &self.programs[lambda_info.program_id.index()].functions
            [lambda_info.function_index as usize]
    }

    fn get_index_of_coroutine_function(
        &self,
        program_id: ProgramId,
        function_index: usize,
    ) -> usize {
        debug_assert!(function_index > 0);
        // It's assumed that a ramp function contains only a single inner (coroutine) function
        // which has been appended to `Program::functions` just before the ramp function.
        let coroutine_index = function_index - 1;
        debug_assert!(coroutine_index < self.programs[program_id.index()].functions.len());
        debug_assert!(matches!(
            self.lambda_registry
                .get(self.programs[program_id.index()].functions[coroutine_index].id)
                .kind,
            LambdaKind::Coroutine
        ));
        coroutine_index
    }

    fn call(
        &mut self,
        caller: &CallContext,
        callable: HandleMut<Object>,
        this: &Value,
        args: &[Value],
        retv: &mut Value,
    ) -> Status {
        logger::debug!(event = "call", ?callable, ?this, ?args);
        let closure = callable.closure();
        let mut callee = caller.new_child(callable, closure, this, args);
        let lambda = Lambda::from(closure.call_stub);
        lambda(self, &mut callee, retv)
    }

    /// Calls an entry lambda function.
    fn call_entry_lambda(
        &mut self,
        lambda_id: LambdaId,
        lambda: Lambda<X>,
        module: bool,
    ) -> Result<Value2, Value2> {
        logger::debug!(event = "call_entry_lambda", ?lambda_id, ?lambda, module);
        let args: [_; 0] = [];
        let mut cc = CallContext::new_for_entry(
            &args,
            if module {
                Value::Undefined
            } else {
                Value::Object(self.builtins.global_object)
            },
        );
        let mut retv = Value::Undefined;
        let status = lambda(self, &mut cc, &mut retv);
        Value2::from(retv).into_result(status)
    }

    fn create_string(&mut self, value: &[u16]) -> Handle<String> {
        let seq = self.heap.alloc_seq(value);
        self.heap.alloc(String::new_heap(seq))
    }

    fn create_string_from_utf8(&mut self, utf8: &str) -> Handle<String> {
        // TODO(perf): inefficient
        let utf16 = utf8.encode_utf16().collect::<Vec<u16>>();
        self.create_string(&utf16)
    }

    fn create_substring(&mut self, string: Handle<String>, start: u32, end: u32) -> Handle<String> {
        debug_assert!(start < end);
        // TODO(perf): inefficient
        let utf16 = string
            .code_units()
            .skip(start as usize)
            .take((end - start) as usize)
            .collect_vec();
        self.create_string(&utf16)
    }

    fn create_capture(&mut self, target: *mut Value) -> HandleMut<Capture> {
        debug_assert!(
            std::alloc::Layout::from_size_align(
                std::mem::size_of::<Capture>(),
                std::mem::align_of::<Capture>()
            )
            .is_ok()
        );

        // SAFETY: `from_size_align()` always succeeds.
        const LAYOUT: std::alloc::Layout = unsafe {
            std::alloc::Layout::from_size_align_unchecked(
                std::mem::size_of::<Capture>(),
                std::mem::align_of::<Capture>(),
            )
        };

        self.heap.alloc_layout_mut(LAYOUT, move |ptr| {
            // SAFETY: `ptr` is a non-null pointer to a `Capture`.
            unsafe {
                ptr.cast::<Capture>().write(Capture {
                    target,
                    escaped: Value::None,
                });
            }
        })
    }

    fn create_closure(
        &mut self,
        lambda: Lambda<X>,
        lambda_id: LambdaId,
        num_captures: u16,
    ) -> HandleMut<Closure> {
        debug_assert!(
            std::alloc::Layout::from_size_align(
                std::mem::offset_of!(Closure, captures),
                std::mem::align_of::<Closure>()
            )
            .is_ok(),
        );

        // SAFETY: `from_size_align()` always succeeds.
        const BASE_LAYOUT: std::alloc::Layout = unsafe {
            std::alloc::Layout::from_size_align_unchecked(
                std::mem::offset_of!(Closure, captures),
                std::mem::align_of::<Closure>(),
            )
        };

        let storage_layout =
            std::alloc::Layout::array::<*mut Capture>(num_captures as usize).unwrap();
        let (layout, _) = BASE_LAYOUT.extend(storage_layout).unwrap();

        self.heap.alloc_layout_mut(layout, move |ptr| {
            // SAFETY: `ptr` is a non-null pointer to a `Closure`.
            unsafe {
                ptr.cast::<Closure>().write(Closure {
                    lambda: lambda.into(),
                    call_stub: lambda.into(),
                    construct_stub: lambda.into(),
                    class_initializer: None,
                    lambda_id,
                    num_captures,
                    captures: [],
                })
            };
            // `closure.captures[]` will be filled with actual pointers to `Captures`.
        })
    }

    fn create_coroutine(
        &mut self,
        closure: HandleMut<Closure>,
        num_locals: u16,
        scratch_buffer_len: u16,
        capture_buffer_len: u16,
    ) -> HandleMut<Coroutine> {
        debug_assert!(
            std::alloc::Layout::from_size_align(
                std::mem::offset_of!(Coroutine, locals),
                std::mem::align_of::<Coroutine>()
            )
            .is_ok()
        );
        // SAFETY: `from_size_align()` always succeeds.
        const BASE_LAYOUT: std::alloc::Layout = unsafe {
            std::alloc::Layout::from_size_align_unchecked(
                std::mem::offset_of!(Coroutine, locals),
                std::mem::align_of::<Coroutine>(),
            )
        };

        // num_locals may be 0.
        let locals_layout = std::alloc::Layout::array::<Value>(num_locals as usize).unwrap();
        let (layout, _) = BASE_LAYOUT.extend(locals_layout).unwrap();

        // scratch_buffer_len may be 0.
        debug_assert_eq!(scratch_buffer_len as usize % size_of::<u64>(), 0);
        // capture_buffer_len may be 0.
        debug_assert_eq!(capture_buffer_len as usize % size_of::<usize>(), 0);
        let n = scratch_buffer_len as usize + capture_buffer_len as usize;
        let scratch_buffer_layout = std::alloc::Layout::array::<u8>(n).unwrap();
        let (layout, _) = layout.extend(scratch_buffer_layout).unwrap();

        self.heap.alloc_layout_mut(layout, move |ptr| {
            // SAFETY: `ptr` is a non-null pointer to a `Coroutine`.
            let coroutine = unsafe { ptr.cast::<Coroutine>().as_mut() };
            coroutine.closure = closure;
            coroutine.state = 0;
            coroutine.num_locals = num_locals;
            coroutine.scope_id = 0;
            coroutine.scratch_buffer_len = scratch_buffer_len;
            coroutine.capture_buffer_len = capture_buffer_len;
            // `coroutine.locals[]` will be initialized in the coroutine.
        })
    }

    fn create_promise(&mut self, coroutine: HandleMut<Coroutine>) -> HandleMut<Promise> {
        self.heap.alloc_mut(Promise::new(coroutine))
    }

    fn create_object(&mut self) -> HandleMut<Object> {
        self.heap.alloc_mut(Object::new())
    }

    fn make_property_key(&mut self, value: Value2) -> Result<PropertyKey, Error> {
        match value {
            Value2::NONE => unreachable!(),
            Value2::UNDEFINED => Ok(Symbol::KEYWORD_UNDEFINED.into()),
            Value2::NULL => Ok(Symbol::KEYWORD_NULL.into()),
            Value2::FALSE => Ok(Symbol::KEYWORD_FALSE.into()),
            Value2::TRUE => Ok(Symbol::KEYWORD_TRUE.into()),
            _ if value.is_string() => Ok(self
                .symbol_registry
                .intern_utf16(value.as_string().make_utf16())
                .into()),
            _ if value.is_object() => runtime_todo!("TODO: make_property_key"),
            _ => {
                debug_assert!(value.is_number());
                Ok(value.as_f64().into())
            }
        }
    }

    // #sec-createdataproperty
    fn create_data_property(
        &mut self,
        object: &mut Object,
        key: &PropertyKey,
        value: Value2,
    ) -> Result<bool, Error> {
        object.define_own_property(key.clone(), Property::data_wec(value))
    }

    // #sec-copydataproperties
    fn copy_data_properties(&mut self, target: &mut Object, source: Value2) -> Result<(), Error> {
        let from = source.to_object()?;
        for (key, prop) in from.iter_own_properties() {
            // TODO: excludedItems
            if prop.is_enumerable() {
                // TODO: 7.3.2 Get ( O, P )
                self.create_data_property(target, key, prop.value())?;
            }
        }
        Ok(())
    }

    fn push_value(&mut self, target: &mut Object, value: Value2) -> Result<(), Error> {
        const LENGTH: PropertyKey = PropertyKey::Symbol(Symbol::LENGTH);

        let length = match target.get_value(&LENGTH) {
            Some(value) if value.is_number() => value.as_f64(),
            _ => unreachable!(),
        };

        if length >= i32::MAX as f64 {
            // TODO(feat): throw a RangeError
        }

        // TODO: error handling
        let _ = self.create_data_property(target, &PropertyKey::from(length), value);

        target.set_value(&LENGTH, (length + 1.0).into());
        Ok(())
    }

    fn build_class(
        &mut self,
        name: Symbol,
        parent: Option<&Value>,
        elements: &[ClassElement],
        cc: &mut CallContext,
        retv: &mut Value,
    ) -> Status {
        logger::debug!(
            event = "build_class",
            ?name,
            ?parent,
            elements.len = elements.len()
        );

        let mut constructor = elements
            .iter()
            .find_map(|element| match element.kind {
                ClassElementKind::Constructor => element.value,
                _ => None,
            })
            .unwrap();

        let mut prototype = match constructor
            .get_own_property(&Symbol::PROTOTYPE.into())
            .unwrap()
            .value()
        {
            value if value.is_object() => value.as_object(),
            _ => unreachable!(),
        };

        let (proto_parent, constructor_parent) = match parent {
            None => (
                Some(self.builtins.object_prototype),
                self.builtins.function_prototype,
            ),
            Some(Value::Null) => (None, self.builtins.function_prototype),
            Some(Value::Object(parent)) if parent.is_constructor() => {
                let proto_parent = match parent.get_value(&Symbol::PROTOTYPE.into()) {
                    Some(Value2::NULL) => None,
                    Some(value) if value.is_object() => Some(value.as_object()),
                    _ => return type_error!(self, retv),
                };
                (proto_parent, *parent)
            }
            _ => return type_error!(self, retv),
        };

        match proto_parent {
            Some(parent) => prototype.set_prototype(parent),
            None => prototype.set_no_prototype(),
        }

        constructor.set_prototype(constructor_parent);

        let fields: Vec<ClassFieldDefinition> = elements
            .iter()
            .filter_map(|element| match element.kind {
                ClassElementKind::Field => Some(ClassFieldDefinition {
                    name: element.key,
                    initializer: element.value,
                }),
                _ => None,
            })
            .collect();
        let fields = self.heap.alloc_seq(&fields);

        let class_initializer = self.heap.alloc(ClassInitializer::new(fields));
        constructor.closure().class_initializer = Some(class_initializer);
        constructor.set_class_constructor();

        for element in elements {
            match element.kind {
                ClassElementKind::Constructor => {
                    let result = prototype.define_own_property(
                        Symbol::CONSTRUCTOR.into(),
                        Property::data_wxc(constructor.into()),
                    );
                    debug_assert!(matches!(result, Ok(true)));
                }
                ClassElementKind::StaticMethod => {
                    let method = element.value.unwrap();
                    debug_assert!(method.is_callable());
                    let result = constructor
                        .define_own_property(element.key.into(), Property::data_wxc(method.into()));
                    debug_assert!(matches!(result, Ok(true)));
                }
                ClassElementKind::Method => {
                    let method = element.value.unwrap();
                    debug_assert!(method.is_callable());
                    let result = prototype
                        .define_own_property(element.key.into(), Property::data_wxc(method.into()));
                    debug_assert!(matches!(result, Ok(true)));
                }
                _ => (),
            }
        }

        for element in elements {
            match element.kind {
                ClassElementKind::StaticField => {
                    let value = if let Some(initializer) = element.value {
                        debug_assert!(initializer.is_callable());
                        let status =
                            self.call(cc, initializer, &Value::Object(constructor), &[], retv);
                        if matches!(status, Status::Exception) {
                            return status;
                        }
                        retv.clone().into()
                    } else {
                        Value2::UNDEFINED
                    };
                    let result = constructor
                        .define_own_property(element.key.into(), Property::data_wec(value));
                    debug_assert!(matches!(result, Ok(true)));
                }
                ClassElementKind::StaticBlock => {
                    let block = element.value.unwrap();
                    debug_assert!(block.is_callable());
                    let status = self.call(cc, block, &Value::Object(constructor), &[], retv);
                    if matches!(status, Status::Exception) {
                        return status;
                    }
                }
                _ => (),
            }
        }

        *retv = Value::Object(constructor);
        Status::Normal
    }

    fn construct(
        &mut self,
        constructor: HandleMut<Object>,
        new_target: HandleMut<Object>,
        cc: &mut CallContext,
        retv: &mut Value,
    ) -> Status {
        logger::debug!(event = "construct", ?constructor, ?new_target);
        if !constructor.is_constructor() {
            return type_error!(self, retv);
        }

        debug_assert!(constructor.is_callable());
        let closure = constructor.closure();

        // Reset the CallContext before calling field initializer functions.
        cc.set_func(constructor);
        cc.set_closure(closure);
        cc.set_new_target(new_target);
        cc.set_this(Value::None);

        let is_base_class = self.is_base_class(constructor);

        // TODO(feat): OrdinaryCallBindThis
        let this = if is_base_class {
            let mut object = self.create_object();
            let prototype = new_target
                .get_own_property(&Symbol::PROTOTYPE.into())
                .map(|prop| prop.value())
                .and_then(|value| {
                    if value.is_object() {
                        Some(value.as_object())
                    } else {
                        None
                    }
                })
                .unwrap_or(self.builtins.object_prototype);
            object.set_prototype(prototype);

            if constructor.is_class_constructor() {
                let status = self.initialize_instance_elements(cc, object, constructor, retv);
                if !matches!(status, Status::Normal) {
                    debug_assert!(matches!(status, Status::Exception));
                    return status;
                }
            }

            cc.set_this(Value::Object(object));
            Value::Object(object)
        } else {
            Value::Undefined
        };

        let stub = Lambda::from(closure.construct_stub);
        let status = stub(self, cc, retv);
        if !matches!(status, Status::Normal) {
            debug_assert!(matches!(status, Status::Exception));
            return status;
        }

        debug_assert!(matches!(status, Status::Normal));
        if matches!(retv, Value::Object(_)) {
            return Status::Normal;
        }

        if is_base_class {
            debug_assert!(matches!(this, Value::Object(_)));
            *retv = this;
            return Status::Normal;
        }

        if !matches!(retv, Value::Undefined) {
            return type_error!(self, retv);
        }

        if !cc.this().is_valid() {
            return reference_error!(self, retv);
        }

        *retv = cc.this().clone();
        debug_assert!(matches!(retv, Value::Object(_)));
        Status::Normal
    }

    fn is_base_class(&self, constructor: HandleMut<Object>) -> bool {
        match constructor.prototype() {
            Some(prototype) => prototype == self.builtins.function_prototype,
            None => true,
        }
    }

    fn initialize_instance_elements(
        &mut self,
        cc: &CallContext,
        mut this: HandleMut<Object>,
        constructor: HandleMut<Object>,
        retv: &mut Value,
    ) -> Status {
        logger::debug!(event = "initialize_instance_elements", ?this, ?constructor);
        debug_assert!(constructor.is_class_constructor());
        let initializer = constructor.closure().class_initializer.unwrap();
        for field in initializer.fields() {
            let value = match field.initializer {
                Some(initializer) => {
                    let status = self.call(cc, initializer, &Value::Object(this), &[], retv);
                    if !matches!(status, Status::Normal) {
                        debug_assert!(matches!(status, Status::Exception));
                        return status;
                    }
                    retv.clone().into()
                }
                None => Value2::UNDEFINED,
            };
            if let Err(err) = this.define_own_property(field.name.into(), Property::data_wec(value))
            {
                *retv = self.create_exception(err);
                return Status::Exception;
            }
        }
        Status::Normal
    }

    //#sec-instanceofoperator
    fn instanceof(&self, value: &Value, target: &Value) -> Result<bool, Error> {
        let target = match target {
            Value::Object(target) => *target,
            _ => return type_error!(),
        };
        // TODO(feat): target.hasInstance(value)
        if !target.is_callable() {
            return type_error!();
        }

        self.ordinary_has_instance(target, value)
    }

    //#sec-ordinaryhasinstance
    fn ordinary_has_instance(
        &self,
        ctor: HandleMut<Object>,
        instance: &Value,
    ) -> Result<bool, Error> {
        if !ctor.is_callable() {
            return Ok(false);
        }
        // TODO(feat): [[BoundTargetFunction]]
        let mut instance = match instance {
            Value::Object(instance) => *instance,
            _ => return Ok(false),
        };
        let proto = match ctor.get_value(&Symbol::PROTOTYPE.into()) {
            Some(value) if value.is_object() => value.as_object(),
            _ => return type_error!(),
        };
        loop {
            instance = match instance.prototype() {
                Some(v) => v,
                _ => return Ok(false),
            };
            if proto == instance {
                return Ok(true);
            }
        }
    }
}

impl<X> Default for Runtime<X>
where
    X: Default,
{
    fn default() -> Self {
        Runtime::with_extension(Default::default())
    }
}

#[cfg(debug_assertions)]
impl<X> Drop for Runtime<X> {
    fn drop(&mut self) {
        self.heap.collect_garbage(&[]);
        assert_eq!(self.heap_stats().num_objects, 0);
    }
}

// TODO(feat): derive(Trace)
impl<X> Trace for Runtime<X> {
    fn trace(&self, visits: &mut jsgc::VisitList) {
        self.builtins.trace(visits);
        // TODO: tracing X if X implements Trace.
    }
}

/// A monitor trait for handling runtime events and debugging hooks.
pub trait Monitor {
    /// Triggered when the debugger should be launched.
    fn on_launch_debugger(&mut self);

    /// Triggered when a function's intermediate representation (IR) is available for printing or
    /// inspection.
    fn on_function_ir(&mut self, id: LambdaId, ir: &dyn std::fmt::Display);

    /// Triggered when a function has been successfully JIT compiled, providing its entry address
    /// and machine code size.
    fn on_jit_compiled(&mut self, id: LambdaId, addr: usize, size: usize);
}

#[derive(Clone, Debug)]
pub struct Error {
    kind: ErrorKind,
    message: Option<&'static String>,
}

impl Error {
    /// Returns the corresponding `ErrorKind` of this error.
    pub fn kind(&self) -> ErrorKind {
        self.kind
    }

    /// Returns the optional message of this error.
    pub fn message(&self) -> Option<&'static String> {
        self.message
    }

    fn new(kind: ErrorKind, message: Option<&'static String>) -> Self {
        Self { kind, message }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum ErrorKind {
    SyntaxError,
    TypeError,
    RangeError,
    InternalError,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_collect_garbage() {
        let mut runtime = BasicRuntime::new();
        runtime.collect_garbage(vec![]);
        // The runtime holds the global object.
        assert!(runtime.heap_stats().num_objects > 0);
    }
}
