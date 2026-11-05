// Vehicle sample scenarios: car top speed and braking, motorcycle lean, tank pivot, six-DOF car. STEPS=1 prints the car top speed scene every step for 4 s instead.
#include <Jolt/Jolt.h>
#include <Jolt/RegisterTypes.h>
#include <Jolt/Core/Factory.h>
#include <Jolt/Core/TempAllocator.h>
#include <Jolt/Core/JobSystemSingleThreaded.h>
#include <Jolt/Physics/PhysicsSettings.h>
#include <Jolt/Physics/PhysicsSystem.h>
#include <Jolt/Physics/Collision/Shape/BoxShape.h>
#include <Jolt/Physics/Collision/Shape/CylinderShape.h>
#include <Jolt/Physics/Collision/Shape/OffsetCenterOfMassShape.h>
#include <Jolt/Physics/Collision/GroupFilterTable.h>
#include <Jolt/Physics/Body/BodyCreationSettings.h>
#include <Jolt/Physics/Constraints/SixDOFConstraint.h>
#include <Jolt/Physics/Vehicle/WheeledVehicleController.h>
#include <Jolt/Physics/Vehicle/MotorcycleController.h>
#include <Jolt/Physics/Vehicle/TrackedVehicleController.h>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <memory>
using namespace JPH;
namespace L { static constexpr ObjectLayer NON_MOVING = 0, MOVING = 1; }
class OLP : public ObjectLayerPairFilter { public: bool ShouldCollide(ObjectLayer a, ObjectLayer b) const override { return a == L::MOVING || b == L::MOVING; } };
class BPL : public BroadPhaseLayerInterface { public: uint GetNumBroadPhaseLayers() const override { return 2; } BroadPhaseLayer GetBroadPhaseLayer(ObjectLayer l) const override { return BroadPhaseLayer((uint8)l); }
#if defined(JPH_EXTERNAL_PROFILE) || defined(JPH_PROFILE_ENABLED)
const char *GetBroadPhaseLayerName(BroadPhaseLayer) const override { return ""; }
#endif
};
class OVB : public ObjectVsBroadPhaseLayerFilter { public: bool ShouldCollide(ObjectLayer a, BroadPhaseLayer b) const override { return a == L::MOVING || b.GetValue() == 1; } };

static TempAllocatorImpl *temp; static JobSystemSingleThreaded *js;
static BPL bpl; static OVB ovb; static OLP olp;

struct World {
  PhysicsSystem ps;
  World(float floor_half) {
    ps.Init(4096, 0, 8192, 4096, bpl, ovb, olp);
    ps.GetBodyInterface().CreateAndAddBody(BodyCreationSettings(new BoxShape(Vec3(floor_half, 1, floor_half), 0.0f), RVec3(0, -1, 0), Quat::sIdentity(), EMotionType::Static, L::NON_MOVING), EActivation::DontActivate);
  }
  BodyInterface &bi() { return ps.GetBodyInterface(); }
  void step(int n = 1) { for (int i = 0; i < n; ++i) ps.Update(1.0f / 60.0f, 1, temp, js); }
};

static float fwd_speed(Body *b) { return b->GetLinearVelocity().Dot(b->GetRotation().RotateAxisZ()); }

static VehicleConstraint *sample_car(World &w, Body *&car) {
  const float hw = 0.9f, hh = 0.2f, hl = 2.0f, r = 0.3f, width = 0.1f;
  RefConst<Shape> car_shape = OffsetCenterOfMassShapeSettings(Vec3(0, -hh, 0), new BoxShape(Vec3(hw, hh, hl))).Create().Get();
  BodyCreationSettings cs(car_shape, RVec3(0, 2, 0), Quat::sIdentity(), EMotionType::Dynamic, L::MOVING);
  cs.mOverrideMassProperties = EOverrideMassProperties::CalculateInertia;
  cs.mMassPropertiesOverride.mMass = 1500.0f;
  car = w.bi().CreateBody(cs); w.bi().AddBody(car->GetID(), EActivation::Activate);
  VehicleConstraintSettings vehicle;
  vehicle.mMaxPitchRollAngle = DegreesToRadians(60.0f);
  float xs[] = { hw, -hw, hw, -hw }, zs[] = { hl - 2 * r, hl - 2 * r, -hl + 2 * r, -hl + 2 * r };
  for (int i = 0; i < 4; ++i) {
    WheelSettingsWV *wh = new WheelSettingsWV;
    wh->mPosition = Vec3(xs[i], -0.9f * hh, zs[i]);
    wh->mMaxSteerAngle = i < 2 ? DegreesToRadians(30) : 0.0f;
    if (i < 2) wh->mMaxHandBrakeTorque = 0.0f;
    wh->mRadius = r; wh->mWidth = width;
    vehicle.mWheels.push_back(wh);
  }
  WheeledVehicleControllerSettings *controller = new WheeledVehicleControllerSettings;
  vehicle.mController = controller;
  controller->mDifferentials.resize(1);
  controller->mDifferentials[0].mLeftWheel = 0;
  controller->mDifferentials[0].mRightWheel = 1;
  vehicle.mAntiRollBars.resize(2);
  vehicle.mAntiRollBars[0].mLeftWheel = 0; vehicle.mAntiRollBars[0].mRightWheel = 1;
  vehicle.mAntiRollBars[1].mLeftWheel = 2; vehicle.mAntiRollBars[1].mRightWheel = 3;
  VehicleConstraint *v = new VehicleConstraint(*car, vehicle);
  static_cast<WheeledVehicleController *>(v->GetController())->SetTireMaxImpulseCallback(
    [](uint, float &l, float &lat, float s, float lf, float latf, float, float, float) { l = 10.0f * lf * s; lat = latf * s; });
  v->SetVehicleCollisionTester(new VehicleCollisionTesterCastCylinder(L::MOVING));
  w.ps.AddConstraint(v); w.ps.AddStepListener(v);
  return v;
}

static void car_top_speed() {
  World w(2000); Body *car; VehicleConstraint *v = sample_car(w, car);
  auto *c = static_cast<WheeledVehicleController *>(v->GetController());
  if (getenv("STEPS")) {
    for (int i = 1; i <= 240; ++i) {
      if (i == 121) { c->SetDriverInput(1, 0, 0, 0); w.bi().ActivateBody(car->GetID()); }
      w.step();
      RVec3 p = car->GetPosition(); Quat q = car->GetRotation(); Vec3 lv = car->GetLinearVelocity(), av = car->GetAngularVelocity();
      printf("%d p=(%.9g %.9g %.9g) q=(%.9g %.9g %.9g %.9g) v=(%.9g %.9g %.9g) w=(%.9g %.9g %.9g)\n", i, (double)p.GetX(), (double)p.GetY(), (double)p.GetZ(), q.GetX(), q.GetY(), q.GetZ(), q.GetW(), lv.GetX(), lv.GetY(), lv.GetZ(), av.GetX(), av.GetY(), av.GetZ());
    }
    exit(0);
  }
  w.step(120);
  printf("car rest y=%.6f v=%.6f\n", car->GetPosition().GetY(), car->GetLinearVelocity().Length());
  c->SetDriverInput(1, 0, 0, 0); w.bi().ActivateBody(car->GetID());
  for (int s = 1; s <= 60; ++s) {
    w.step(60);
    float wheel = 0; for (Wheel *wh : v->GetWheels()) wheel += wh->GetAngularVelocity() * 0.25f;
    if (s % 5 == 0) printf("car t=%d speed=%.4f gear=%d rpm=%.2f wheelw=%.3f x=%.4f\n", s, fwd_speed(car), c->GetTransmission().GetCurrentGear(), c->GetEngine().GetCurrentRPM(), wheel, car->GetPosition().GetX());
  }
}

static void car_brake() {
  World w(500); Body *car; VehicleConstraint *v = sample_car(w, car);
  auto *c = static_cast<WheeledVehicleController *>(v->GetController());
  w.step(60);
  c->SetDriverInput(1, 0, 0, 0); w.bi().ActivateBody(car->GetID());
  w.step(300);
  float speed = fwd_speed(car); float z = car->GetPosition().GetZ();
  c->SetDriverInput(0, 0, 1, 0);
  int steps = 0; while (w.bi().IsActive(car->GetID()) && steps < 600) { w.step(); ++steps; }
  printf("brake speed=%.4f distance=%.4f steps=%d\n", speed, car->GetPosition().GetZ() - z, steps);
}

static void car_turn() {
  World w(500); Body *car; VehicleConstraint *v = sample_car(w, car);
  auto *c = static_cast<WheeledVehicleController *>(v->GetController());
  w.step(60);
  c->SetDriverInput(0.3f, 1, 0, 0); w.bi().ActivateBody(car->GetID());
  w.step(240);
  Vec3 lv = car->GetLinearVelocity(), av = car->GetAngularVelocity();
  printf("turn speed=%.4f wy=%.4f radius=%.4f\n", lv.Length(), av.GetY(), lv.Length() / -av.GetY());
}

static void motorcycle() {
  World w(500);
  const float hw = 0.2f, hh = 0.3f, hl = 0.4f;
  RefConst<Shape> shape = OffsetCenterOfMassShapeSettings(Vec3(0, -hh, 0), new BoxShape(Vec3(hw, hh, hl))).Create().Get();
  BodyCreationSettings bs(shape, RVec3(0, 2, 0), Quat::sIdentity(), EMotionType::Dynamic, L::MOVING);
  bs.mOverrideMassProperties = EOverrideMassProperties::CalculateInertia;
  bs.mMassPropertiesOverride.mMass = 240.0f;
  Body *body = w.bi().CreateBody(bs); w.bi().AddBody(body->GetID(), EActivation::Activate);
  VehicleConstraintSettings vehicle; vehicle.mMaxPitchRollAngle = DegreesToRadians(60.0f);
  WheelSettingsWV *front = new WheelSettingsWV;
  front->mPosition = Vec3(0, -0.9f * hh, 0.75f); front->mMaxSteerAngle = DegreesToRadians(30);
  front->mSuspensionDirection = Vec3(0, -1, Tan(DegreesToRadians(30))).Normalized(); front->mSteeringAxis = -front->mSuspensionDirection;
  front->mRadius = 0.31f; front->mWidth = 0.05f; front->mSuspensionMinLength = 0.3f; front->mSuspensionMaxLength = 0.5f;
  front->mSuspensionSpring.mFrequency = 1.5f; front->mMaxBrakeTorque = 500;
  WheelSettingsWV *back = new WheelSettingsWV;
  back->mPosition = Vec3(0, -0.9f * hh, -0.75f); back->mMaxSteerAngle = 0;
  back->mRadius = 0.31f; back->mWidth = 0.05f; back->mSuspensionMinLength = 0.3f; back->mSuspensionMaxLength = 0.5f;
  back->mSuspensionSpring.mFrequency = 2.0f; back->mMaxBrakeTorque = 250;
  vehicle.mWheels = { front, back };
  MotorcycleControllerSettings *controller = new MotorcycleControllerSettings;
  controller->mEngine.mMaxTorque = 150; controller->mEngine.mMinRPM = 1000; controller->mEngine.mMaxRPM = 10000;
  controller->mTransmission.mShiftDownRPM = 2000; controller->mTransmission.mShiftUpRPM = 8000;
  controller->mTransmission.mGearRatios = { 2.27f, 1.63f, 1.3f, 1.09f, 0.96f, 0.88f };
  controller->mTransmission.mReverseGearRatios = { -4.0f };
  controller->mTransmission.mClutchStrength = 2.0f;
  vehicle.mController = controller;
  controller->mDifferentials.resize(1);
  controller->mDifferentials[0].mLeftWheel = -1; controller->mDifferentials[0].mRightWheel = 1;
  controller->mDifferentials[0].mDifferentialRatio = 1.93f * 40.0f / 16.0f;
  VehicleConstraint *v = new VehicleConstraint(*body, vehicle);
  v->SetVehicleCollisionTester(new VehicleCollisionTesterCastCylinder(L::MOVING, 1.0f));
  w.ps.AddConstraint(v); w.ps.AddStepListener(v);
  auto *c = static_cast<MotorcycleController *>(v->GetController());
  w.step(120);
  printf("moto rest upy=%.6f y=%.6f\n", body->GetRotation().RotateAxisY().GetY(), body->GetPosition().GetY());
  c->SetDriverInput(1, 0, 0, 0); w.bi().ActivateBody(body->GetID());
  w.step(180);
  printf("moto straight upy=%.6f speed=%.4f\n", body->GetRotation().RotateAxisY().GetY(), fwd_speed(body));
  c->SetDriverInput(0.5f, 1, 0, 0);
  float max_lean = 0, min_upy = 1;
  for (int i = 0; i < 180; ++i) {
    w.step();
    Vec3 up = body->GetRotation().RotateAxisY(), f = body->GetRotation().RotateAxisZ();
    Vec3 right = f.Cross(Vec3::sAxisY()).Normalized();
    max_lean = max(max_lean, ASin(up.Dot(right))); min_upy = min(min_upy, up.GetY());
  }
  printf("moto turn wy=%.4f max_lean=%.4f min_upy=%.4f speed=%.4f\n", body->GetAngularVelocity().GetY(), max_lean, min_upy, fwd_speed(body));
}

static void tank() {
  World w(500);
  const float hw = 1.7f, hh = 0.5f, hl = 3.2f;
  static Vec3 wheel_pos[] = { Vec3(0, -0.0f, 2.95f), Vec3(0, -0.3f, 2.1f), Vec3(0, -0.3f, 1.4f), Vec3(0, -0.3f, 0.7f), Vec3(0, -0.3f, 0.0f), Vec3(0, -0.3f, -0.7f), Vec3(0, -0.3f, -1.4f), Vec3(0, -0.3f, -2.1f), Vec3(0, -0.0f, -2.75f) };
  RefConst<Shape> shape = OffsetCenterOfMassShapeSettings(Vec3(0, -hh, 0), new BoxShape(Vec3(hw, hh, hl))).Create().Get();
  BodyCreationSettings bs(shape, RVec3(0, 2, 0), Quat::sIdentity(), EMotionType::Dynamic, L::MOVING);
  bs.mOverrideMassProperties = EOverrideMassProperties::CalculateInertia;
  bs.mMassPropertiesOverride.mMass = 4000.0f;
  Body *body = w.bi().CreateBody(bs); w.bi().AddBody(body->GetID(), EActivation::Activate);
  VehicleConstraintSettings vehicle; vehicle.mMaxPitchRollAngle = DegreesToRadians(60.0f);
  TrackedVehicleControllerSettings *controller = new TrackedVehicleControllerSettings;
  vehicle.mController = controller;
  for (int t = 0; t < 2; ++t) {
    VehicleTrackSettings &track = controller->mTracks[t];
    track.mDrivenWheel = (uint)(vehicle.mWheels.size() + std::size(wheel_pos) - 1);
    for (uint wheel = 0; wheel < std::size(wheel_pos); ++wheel) {
      WheelSettingsTV *wh = new WheelSettingsTV;
      wh->mPosition = wheel_pos[wheel]; wh->mPosition.SetX(t == 0 ? hw : -hw);
      wh->mRadius = 0.3f; wh->mWidth = 0.1f; wh->mSuspensionMinLength = 0.3f;
      wh->mSuspensionMaxLength = wheel == 0 || wheel == std::size(wheel_pos) - 1 ? 0.3f : 0.5f;
      wh->mSuspensionSpring.mFrequency = 1.0f;
      track.mWheels.push_back((uint)vehicle.mWheels.size());
      vehicle.mWheels.push_back(wh);
    }
  }
  VehicleConstraint *v = new VehicleConstraint(*body, vehicle);
  v->SetVehicleCollisionTester(new VehicleCollisionTesterRay(L::MOVING));
  w.ps.AddConstraint(v); w.ps.AddStepListener(v);
  auto *c = static_cast<TrackedVehicleController *>(v->GetController());
  w.step(120);
  RVec3 start = body->GetPosition();
  printf("tank rest y=%.6f\n", start.GetY());
  c->SetDriverInput(1, -1, 1, 0); w.bi().ActivateBody(body->GetID());
  w.step(180);
  Vec3 d = Vec3(body->GetPosition() - start); d.SetY(0);
  printf("tank pivot wy=%.4f moved=%.4f track0=%.4f track1=%.4f\n", body->GetAngularVelocity().GetY(), d.Length(), c->GetTracks()[0].mAngularVelocity, c->GetTracks()[1].mAngularVelocity);
  c->SetDriverInput(1, 1, 1, 0);
  w.step(180);
  printf("tank straight speed=%.4f\n", fwd_speed(body));
}

static void sixdof() {
  World w(500);
  const float hw = 0.9f, hh = 0.2f, hl = 2.0f, hwh = 0.3f, hww = 0.05f, travel = 0.5f, max_steer = DegreesToRadians(30);
  Vec3 wheel_position[] = { Vec3(-hw, -hh, hl - 2 * hwh), Vec3(hw, -hh, hl - 2 * hwh), Vec3(-hw, -hh, -hl + 2 * hwh), Vec3(hw, -hh, -hl + 2 * hwh) };
  RVec3 position(0, 2, 0);
  Ref<CylinderShape> wheel_shape = new CylinderShape(hww, hwh); wheel_shape->SetDensity(1.0e4f);
  Ref<GroupFilterTable> group_filter = new GroupFilterTable;
  Body *car = w.bi().CreateBody(BodyCreationSettings(new BoxShape(Vec3(hw, hh, hl)), position, Quat::sIdentity(), EMotionType::Dynamic, L::MOVING));
  car->SetCollisionGroup(CollisionGroup(group_filter, 0, 0));
  w.bi().AddBody(car->GetID(), EActivation::Activate);
  using EAxis = SixDOFConstraintSettings::EAxis;
  SixDOFConstraint *wheels[4];
  for (int i = 0; i < 4; ++i) {
    bool front = i < 2, left = i % 2 == 0;
    RVec3 p1 = position + wheel_position[i], p2 = p1 - Vec3(0, travel, 0);
    Body &wheel = *w.bi().CreateBody(BodyCreationSettings(wheel_shape, p2, Quat::sRotation(Vec3::sAxisZ(), 0.5f * JPH_PI), EMotionType::Dynamic, L::MOVING));
    wheel.SetFriction(1.0f); wheel.SetCollisionGroup(CollisionGroup(group_filter, 0, 0));
    w.bi().AddBody(wheel.GetID(), EActivation::Activate);
    SixDOFConstraintSettings s;
    s.mPosition1 = p1; s.mPosition2 = p2;
    s.mAxisX1 = s.mAxisX2 = left ? -Vec3::sAxisX() : Vec3::sAxisX();
    s.mAxisY1 = s.mAxisY2 = Vec3::sAxisY();
    s.MakeFixedAxis(EAxis::TranslationX); s.SetLimitedAxis(EAxis::TranslationY, -travel, travel); s.MakeFixedAxis(EAxis::TranslationZ);
    s.mMotorSettings[EAxis::TranslationY] = MotorSettings(2.0f, 1.0f, 1.0e5f, 0.0f);
    if (front) s.SetLimitedAxis(EAxis::RotationY, -max_steer, max_steer); else s.MakeFixedAxis(EAxis::RotationY);
    s.MakeFixedAxis(EAxis::RotationZ); s.MakeFreeAxis(EAxis::RotationX);
    s.mMotorSettings[EAxis::RotationX] = MotorSettings(2.0f, 1.0f, 0.0f, 0.5e4f);
    if (front) s.mMotorSettings[EAxis::RotationY] = s.mMotorSettings[EAxis::RotationZ] = MotorSettings(10.0f, 1.0f, 0.0f, 1.0e6f);
    SixDOFConstraint *c = static_cast<SixDOFConstraint *>(s.Create(*car, wheel));
    w.ps.AddConstraint(c); wheels[i] = c;
    c->SetTargetPositionCS(Vec3(0, -travel, 0)); c->SetMotorState(EAxis::TranslationY, EMotorState::Position);
    if (front) { c->SetTargetOrientationCS(Quat::sIdentity()); c->SetMotorState(EAxis::RotationY, EMotorState::Position); c->SetMotorState(EAxis::RotationZ, EMotorState::Position); }
  }
  auto drive = [&](float steer) {
    float speed = 10.0f * JPH_PI;
    for (int i = 0; i < 2; ++i) {
      wheels[i]->SetTargetOrientationCS(Quat::sRotation(Vec3::sAxisY(), steer));
      wheels[i]->SetTargetAngularVelocityCS(Vec3(i % 2 == 0 ? -speed : speed, 0, 0));
      wheels[i]->SetMotorState(EAxis::RotationX, EMotorState::Velocity);
    }
    w.bi().ActivateBody(car->GetID());
  };
  w.step(60);
  drive(0); w.step(180);
  printf("sixdof straight speed=%.4f z=%.4f x=%.4f\n", fwd_speed(car), car->GetPosition().GetZ(), car->GetPosition().GetX());
  drive(max_steer); w.step(120);
  printf("sixdof steer wy=%.4f upy=%.4f\n", car->GetAngularVelocity().GetY(), car->GetRotation().RotateAxisY().GetY());
}

int main() {
  RegisterDefaultAllocator(); Factory::sInstance = new Factory(); RegisterTypes();
  temp = new TempAllocatorImpl(256 << 20); js = new JobSystemSingleThreaded(cMaxPhysicsJobs);
  car_top_speed(); car_brake(); car_turn(); motorcycle(); tank(); sixdof();
  return 0;
}
