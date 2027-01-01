//! Running small ONNX models with the machine-learning runtime that is part of Windows
//! (`Windows.AI.MachineLearning`): no extra DLL to ship, on the graphics card through DirectML when
//! it can, otherwise on the processor.

use crate::wic::{init_com, WinResult};
use toolshed_kit::{err, Result};
use windows::core::{Interface, HSTRING};
use windows::AI::MachineLearning::*;
use windows::Storage::Streams::{DataWriter, InMemoryRandomAccessStream, RandomAccessStreamReference};

pub enum Source<'a> {
    Bytes(&'a [u8]),
    File(&'a std::path::Path),
}

pub struct Model {
    model: LearningModel,
    session: LearningModelSession,
    pub on_gpu: bool,
    input: HSTRING,
}

fn load_model(source: &Source) -> WinResult<LearningModel> {
    match source {
        Source::File(path) => LearningModel::LoadFromFilePath(&HSTRING::from(*path)),
        Source::Bytes(bytes) => {
            let stream = InMemoryRandomAccessStream::new()?;
            let writer = DataWriter::CreateDataWriter(&stream)?;
            writer.WriteBytes(bytes)?;
            writer.StoreAsync()?.get()?;
            writer.DetachStream()?;
            stream.Seek(0)?;
            LearningModel::LoadFromStream(&RandomAccessStreamReference::CreateFromStream(&stream)?)
        }
    }
}

fn session(model: &LearningModel, kind: LearningModelDeviceKind) -> WinResult<LearningModelSession> {
    let device = LearningModelDevice::Create(kind)?;
    LearningModelSession::CreateFromModelOnDevice(model, &device)
}

impl Model {
    /// `gpu` asks for DirectML; the processor is used when that fails (or when `gpu` is false, for
    /// models so small that the trip to the graphics card costs more than the work).
    pub fn load(source: Source, gpu: bool) -> Result<Model> {
        init_com();
        let failed = |e: windows::core::Error| err!("Couldn't load the model: {}", e.message());
        let model = load_model(&source).map_err(failed)?;
        let input = model.InputFeatures().and_then(|f| f.GetAt(0)).and_then(|f| f.Name()).map_err(failed)?;
        if gpu {
            if let Ok(session) = session(&model, LearningModelDeviceKind::DirectXHighPerformance) {
                return Ok(Model { model, session, on_gpu: true, input });
            }
        }
        let session = session(&model, LearningModelDeviceKind::Cpu).map_err(failed)?;
        Ok(Model { model, session, on_gpu: false, input })
    }

    fn evaluate(&self, shape: &[i64], data: &[f32], outputs: &[&str]) -> WinResult<Vec<Vec<f32>>> {
        let shape: windows_collections::IIterable<i64> = shape.to_vec().into();
        let tensor = TensorFloat::CreateFromArray(&shape, data)?;
        let binding = LearningModelBinding::CreateFromSession(&self.session)?;
        binding.Bind(&self.input, &tensor)?;
        let result = self.session.Evaluate(&binding, &HSTRING::new())?;
        let map = result.Outputs()?;
        let mut out = Vec::with_capacity(outputs.len());
        for name in outputs {
            let tensor: TensorFloat = map.Lookup(&HSTRING::from(*name))?.cast()?;
            let view = tensor.GetAsVectorView()?;
            let mut values = vec![0f32; view.Size()? as usize];
            view.GetMany(0, &mut values)?;
            out.push(values);
        }
        Ok(out)
    }

    /// Feeds one tensor in and returns the named outputs as flat arrays. If the graphics card gives
    /// up part way (driver, memory), the work is redone on the processor.
    pub fn run(&mut self, shape: &[i64], data: &[f32], outputs: &[&str]) -> Result<Vec<Vec<f32>>> {
        init_com();
        match self.evaluate(shape, data, outputs) {
            Ok(v) => Ok(v),
            Err(first) => {
                if self.on_gpu {
                    if let Ok(cpu) = session(&self.model, LearningModelDeviceKind::Cpu) {
                        self.session = cpu;
                        self.on_gpu = false;
                        return self.evaluate(shape, data, outputs).map_err(|e| err!("The model couldn't run: {}", e.message()));
                    }
                }
                Err(err!("The model couldn't run: {}", first.message()))
            }
        }
    }

    pub fn output_names(&self) -> Vec<String> {
        let mut names = Vec::new();
        if let Ok(features) = self.model.OutputFeatures() {
            for i in 0..features.Size().unwrap_or(0) {
                if let Ok(name) = features.GetAt(i).and_then(|f| f.Name()) {
                    names.push(name.to_string());
                }
            }
        }
        names
    }
}
