use super::*;
use osg_mapping::{engine::{Counter,Reason,typed::{Phase,Frame,Change}},program::{ControllerAxis,Endpoint as RuntimeEndpoint},profile::AxisRange};

fn feed(phase:&mut Phase,source:&str,sequence:u64,at:u64,value:crate::PortValue){
    phase.accept(Frame{source:source.into(),generation:Counter(1),sequence:Counter(sequence),captured_us:Counter(at),reason:if sequence==1{Reason::Baseline}else{Reason::Change},changes:vec![Change{port_id:"button".into(),sample:SignalSample::scalar(value)}]}).unwrap();
}
fn engine(axis:bool)->(Phase,RuntimeEndpoint){
    let mut document=button_graph();document.bindings.push(edge("button-b",("device-b","button"),("controller","button")));
    if axis {
        document.virtual_outputs[0].layout.buttons.clear();
        document.virtual_outputs[0].layout.axes.push(ControllerAxis{port_id:"button".into(),range:AxisRange::Bipolar,fallback:0});
        let contract=PortContract::State{schema:ScalarSchema::Integer{min:-32768,max:32767,unit:None},freshness_ms:1000,fallback:Some(crate::PortValue::Number(0.0))};
        for resource in &mut document.resources{resource.ports[0].contract=contract.clone();}
        document.virtual_outputs[0].ports[0].contract=contract;
    }
    crate::validate_document(&document).unwrap();
    let report=compile(&document,&snapshot(&document));assert!(!has_errors(&report),"{:?}",report.diagnostics);
    let plan=report.plan.unwrap();assert_eq!(plan.program.sinks.len(),1);assert_eq!(document.bindings.len(),2);
    let output=plan.program.sinks[0].from.clone();
    (Phase::new(plan.program,Counter(1),"b3738156-6794-42dc-978b-2376dce0c6c6".into()).unwrap(),output)
}

#[test]
fn shared_buttons_remain_pressed_until_every_source_releases(){
    let(mut phase,output)=engine(false);
    for(source,sequence,at,pressed,expected)in[("device-a",1,0,false,false),("device-b",1,1,false,false),("device-a",2,2,true,true),("device-b",2,3,true,true),("device-a",3,4,false,true),("device-b",3,5,false,false)]{
        feed(&mut phase,source,sequence,at,crate::PortValue::Boolean(pressed));
        if at>0{assert_eq!(phase.sample(&output),Some(&SignalSample::scalar(crate::PortValue::Boolean(expected))));}
    }
}

#[test]
fn shared_axes_follow_value_changes_and_ignore_unchanged_refreshes(){
    let(mut phase,output)=engine(true);
    for(source,sequence,at,value,expected)in[("device-a",1,0,0.0,0.0),("device-b",1,1,0.0,0.0),("device-a",2,2,100.0,100.0),("device-b",2,3,0.0,100.0),("device-b",3,4,-100.0,-100.0),("device-a",3,5,100.0,-100.0),("device-a",4,6,101.0,101.0)]{
        feed(&mut phase,source,sequence,at,crate::PortValue::Number(value));
        if at>0{assert_eq!(phase.sample(&output),Some(&SignalSample::scalar(crate::PortValue::Number(expected))));}
    }
}
